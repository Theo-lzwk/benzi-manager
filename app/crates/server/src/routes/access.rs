use super::*;
use benzi_core::remote_access::{AccessError, AccessSession, Grant};
use http::{request::Parts, Method};

impl From<AccessError> for ApiError {
    fn from(e: AccessError) -> Self {
        match e {
            AccessError::Unauthorized => Self::Unauthorized,
            AccessError::Forbidden => Self::Missing,
            AccessError::Conflict => Self::Stale,
            AccessError::Storage => Self::Internal,
        }
    }
}

fn check_role(access: Access, role: &str) -> Result<bool, ApiError> {
    match (access, role) {
        (Access::SignedIn, "reader") => Ok(false),
        (Access::SignedIn | Access::Admin, "admin") => Ok(true),
        _ => Err(ApiError::Forbidden),
    }
}

fn me(mut info: Value, s: &remote::Session) -> Response {
    info["role"] = json!(s.role);
    info["userId"] = json!(s.user_id);
    info["sessionId"] = json!(s.id);
    info["expiresAt"] = json!(s.expires_at);
    info["deviceName"] = json!(s.device_name);
    output(info)
}
fn logged_out() -> Response {
    (
        StatusCode::NO_CONTENT,
        [(
            header::SET_COOKIE,
            "benzi_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0",
        )],
    )
        .into_response()
}

fn list(host: &dyn ServerHost, s: AccessSession) -> Response {
    let mut selected = None;
    let mut libraries = Vec::new();
    for g in s.grants {
        if let Some(summary) = host.summary(&g.library_uid, g.data_generation) {
            if s.selected_uid.as_ref() == Some(&g.library_uid) {
                selected = Some(g.library_uid.clone());
            }
            libraries.push(json!({"libraryUid":g.library_uid,"dataGeneration":g.data_generation.to_string(),"name":summary.name,"icon":summary.icon,
                "workCount":summary.work_count.to_string(),"unavailable":summary.unavailable,"role":g.role}));
        }
    }
    output(
        json!({"libraries":libraries,"libraryUid":selected,"selectionEpoch":s.epoch.to_string()}),
    )
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Context {
    library_uid: String,
    data_generation: String,
    selection_epoch: String,
}

fn context(parts: &Parts, params: &mut Params) -> Result<Option<Context>, ApiError> {
    let path = parts.uri.path();
    let media = matches!(
        path.split('/').collect::<Vec<_>>().as_slice(),
        ["", "comic", "editions", _, "cover"] | ["", "comic", "editions", _, "pages" | "thumb", _]
    );
    let mut take = |key: &str, header: &str| -> Result<Option<String>, ApiError> {
        let mut values = parts.headers.get_all(header).iter();
        let h = values
            .next()
            .map(|v| v.to_str().map(str::to_owned).map_err(|_| ApiError::Stale))
            .transpose()?;
        let q = params.remove(key);
        if values.next().is_some() || (!media && q.is_some()) || (media && h.is_some() && h != q) {
            return Err(ApiError::Stale);
        }
        Ok(if media { q } else { h })
    };
    let uid = take("libraryUid", "x-library-uid")?;
    let generation = take("dataGeneration", "x-data-generation")?;
    let epoch = take("selectionEpoch", "x-selection-epoch")?;
    match (uid, generation, epoch) {
        (None, None, None) => Ok(None),
        (Some(library_uid), Some(data_generation), Some(selection_epoch)) => Ok(Some(Context {
            library_uid,
            data_generation,
            selection_epoch,
        })),
        _ => Err(ApiError::Stale),
    }
}

fn authorize<'a>(
    s: &'a AccessSession,
    ctx: Option<&Context>,
    select: bool,
    access: Access,
) -> Result<&'a Grant, ApiError> {
    let uid = match ctx {
        Some(ctx) => &ctx.library_uid,
        None if s.negotiated => return Err(ApiError::Stale),
        None => s.selected_uid.as_ref().ok_or(ApiError::Missing)?,
    };
    let grant = s
        .grants
        .iter()
        .find(|g| &g.library_uid == uid)
        .ok_or(ApiError::Missing)?;
    // 已授权目标先按有效角色拒写，再判断旧选择；不查询业务对象。
    check_role(access, &grant.role)?;
    if let Some(ctx) = ctx {
        if !s.negotiated
            || (!select && s.selected_uid.as_ref() != Some(uid))
            || ctx.data_generation != grant.data_generation.to_string()
            || ctx.selection_epoch != s.epoch.to_string()
        {
            return Err(ApiError::Stale);
        }
    }
    Ok(grant)
}

fn query(parts: &Parts) -> Result<Params, ApiError> {
    let Query(pairs) =
        Query::<Vec<(String, String)>>::try_from_uri(&parts.uri).map_err(|_| ApiError::Bad)?;
    let mut params = Params::new();
    for (key, v) in pairs {
        if matches!(
            key.as_str(),
            "libraryUid" | "selectionEpoch" | "dataGeneration" | "v"
        ) && params.contains_key(&key)
        {
            return Err(ApiError::Stale);
        }
        params.insert(key, v);
    }
    Ok(params)
}

pub(super) fn protected(
    app: &App,
    access: Access,
    parts: &Parts,
    body: impl FnOnce() -> Result<(Value, bool), ApiError>,
    info: Value,
) -> Reply {
    let hash = auth::session_hash(&parts.headers)?;
    let path = parts.uri.path();
    let reading = path.starts_with("/works/") && path.contains("/reading-tags");
    let (host, store) = match &app.source {
        Source::Single(backend) => {
            let s = auth::single_session(app, backend.as_ref(), hash)?;
            let admin = check_role(access, &s.role)?;
            if reading {
                return Err(ApiError::Missing);
            }
            let (data, empty) = body()?;
            match path {
                "/auth/me" => return Ok(me(info, &s)),
                "/auth/logout" => {
                    backend
                        .db()
                        .write(move |tx| remote::revoke(tx, Some(s.id)))?;
                    return Ok(logged_out());
                }
                "/libraries" | "/libraries/select" => return Err(ApiError::Missing),
                _ => {}
            }
            let business_app = Business {
                shared: app,
                backend: backend.clone(),
                cache_scope: s.id.to_string(),
                version_required: false,
            };
            return business(business_app, parts, query(parts)?, data, empty, admin);
        }
        Source::Hosted(host, store) => (host.as_ref(), store),
    };
    // 由实际工作线程持锁直到业务库同步写事务提交或回滚。HTTP Future
    // 因断开而取消时，排队中的撤权、改选、登出或关停仍会等到这里结束。
    let guard = store.gate()?;
    let ensure_open = || {
        if app.closing.load(Ordering::Acquire) {
            Err(ApiError::Unavailable)
        } else {
            Ok(())
        }
    };
    ensure_open()?;
    let s = guard.lookup(hash, now())?;
    if s.session.role == "reader" && !app.cfg.guest_enabled {
        return Err(ApiError::Unauthorized);
    }
    let id = s.session.id;
    match path {
        "/auth/me" => {
            body()?;
            return Ok(me(info, &s.session));
        }
        "/auth/logout" => {
            body()?;
            verify_same_origin(app, &parts.headers)?;
            guard.revoke(Some(id))?;
            return Ok(logged_out());
        }
        "/libraries" => {
            body()?;
            verify_same_origin(app, &parts.headers)?;
            // HEAD 仅探测，不使旧客户端永久进入多库模式。
            if parts.method == Method::HEAD {
                return Ok(StatusCode::OK.into_response());
            }
            return Ok(list(host, guard.negotiate(id)?));
        }
        "/libraries/select" => {
            verify_same_origin(app, &parts.headers)?;
            let ctx: Context = serde_json::from_value(body()?.0).map_err(|_| ApiError::Bad)?;
            let g = authorize(&s, Some(&ctx), true, access)?;
            // 切换只更新访问上下文。即使是管理员也不在这里激活业务维护。
            let target = host
                .resolve(&g.library_uid, g.data_generation, true)
                .filter(|target| target.validate_read())
                .ok_or(ApiError::Missing)?;
            ensure_open()?;
            let selected = guard.select(id, &g.library_uid, s.epoch)?;
            drop(target);
            return Ok(list(host, selected));
        }
        _ => {}
    }
    let mut params = query(parts)?;
    let ctx = context(parts, &mut params)?;
    let g = authorize(&s, ctx.as_ref(), false, access)?;
    let admin = g.role == "admin";
    if !matches!(parts.method, Method::GET | Method::HEAD) {
        verify_same_origin(app, &parts.headers)?;
    }
    let (data, empty) = body()?;
    let request = if reading {
        if !host.supports_reading_tags() {
            return Err(ApiError::Missing);
        }
        if ctx.is_none() {
            return Err(ApiError::Stale);
        }
        if !params.is_empty() {
            return Err(ApiError::Bad);
        }
        Some(reading_tags::Request::parse(path, &data, empty)?)
    } else {
        None
    };
    let backend = host
        .resolve(
            &g.library_uid,
            g.data_generation,
            !admin || (reading && parts.method != Method::POST),
        )
        .ok_or(ApiError::Missing)?;
    let business_app = Business {
        shared: app,
        backend: backend.clone(),
        cache_scope: format!("{}-{}-{}-{}", g.library_uid, g.data_generation, id, s.epoch),
        version_required: s.negotiated,
    };
    // 获取运行对象可涉及冷启动，进入实际业务操作前及交付响应前均复核。
    let verify = || {
        ensure_open()?;
        let current = guard.lookup(hash, now())?;
        if current.session.id != id
            || current.epoch != s.epoch
            || authorize(&current, ctx.as_ref(), false, access)?.role != g.role
        {
            return Err(ApiError::Stale);
        }
        Ok(())
    };
    verify()?;
    let response = if let Some(request) = request {
        request.run(&business_app, &s, g, verify)
    } else {
        business(business_app, parts, params, data, empty, admin)
    };
    if !backend.validate_read() {
        // 在源文件失效时丢弃可能已经进入共享缓存的临时图像。
        *app.images.lock().map_err(|_| ApiError::Internal)? = Default::default();
        return Err(ApiError::Missing);
    }
    verify()?;
    response
}
