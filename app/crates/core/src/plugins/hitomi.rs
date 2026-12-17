use super::*;
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;
pub(super) struct Hitomi;
fn identifier(input: &str) -> ResultOf<u64> {
    let input = input.trim();
    let Some(path) = input.strip_prefix("https://hitomi.la/") else {
        return number(input);
    };
    let path = path.strip_suffix(".html").ok_or(InvalidInput)?;
    let id = path
        .strip_prefix("galleries/")
        .or_else(|| path.rsplit('/').next()?.rsplit_once('-').map(|(_, id)| id))
        .ok_or(InvalidInput)?;
    number(id)
}
fn marked(v: &Value) -> bool {
    v == true || v == 1 || v == "1"
}
impl Plugin for Hitomi {
    fn info(&self) -> &'static PluginInfo {
        &PluginInfo {
            id: "hitomi",
            name: "Hitomi",
            description: "按关键词搜索，或按画廊编号/链接直查",
            supported_kinds: &[WorkKind::Comic],
            allowed_hosts: &["ltn.gold-usergeneratedcontent.net"],
            supports_search: true,
            supports_direct_lookup: true,
            offline: false,
            default_enabled: true,
        }
    }
    fn check_response(&self, status: u16, _body: &str) -> ResultOf<()> {
        if status == 206 {
            Ok(())
        } else {
            check_status(status)
        }
    }

    fn search_candidates(
        &self,
        query: &str,
        fetch: &(dyn Fn(PluginRequest) -> ResultOf<Vec<u8>> + Sync),
    ) -> ResultOf<Vec<PluginCandidate>> {
        let normalized = validate_query(query)?
            .nfkc()
            .collect::<String>()
            .to_lowercase();
        let mut seen = HashSet::new();
        let tokens: Vec<_> = validate_query(&normalized)?
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| word.len() > 1 && seen.insert(*word))
            .take(5)
            .collect();
        if tokens.is_empty() {
            return Ok(vec![]);
        }
        let raw = fetch(PluginRequest::get(format!("{INDEX}/version")))?;
        let version = std::str::from_utf8(&raw).map_err(|_| ParseFailed)?.trim();
        if version.is_empty() || version.len() > 32 || !version.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(ParseFailed);
        }
        let base = format!("{INDEX}/galleries.{version}");
        let root = read_range(fetch, &base, "index", 0, NODE_SIZE)?;
        let mut scores = HashMap::<i32, usize>::new();
        let mut hits = 0;
        let matches = parallel(tokens, |token| {
            let key = sha256(token.as_bytes());
            let Some((offset, length)) = lookup_key(fetch, &base, &root, &key[..4])? else {
                return Ok(HashSet::new());
            };
            let bytes = read_range(fetch, &base, "data", offset, length.min(40004))?;
            let mut data = bytes.as_slice();
            let count = read_count(&mut data)?;
            if count > (length - 4) / 4 {
                return Err(ParseFailed);
            }
            let mut ids = HashSet::new();
            for _ in 0..count.min(10000) {
                let id = i32::from_be_bytes(read(&mut data)?);
                if id > 0 {
                    ids.insert(id);
                }
            }
            Ok(ids)
        })?;
        for ids in matches {
            let ids = ids?;
            if !ids.is_empty() {
                hits += 1;
                for id in ids {
                    *scores.entry(id).or_default() += 1;
                }
            }
        }
        let mut ranked: Vec<_> = scores.into_iter().map(|(id, n)| (n, id)).collect();
        ranked.sort_unstable_by(|a, b| b.cmp(a));
        if ranked.first().is_some_and(|(n, _)| *n == hits) {
            ranked.retain(|(n, _)| *n == hits);
        }
        let mut candidates = vec![];
        let galleries = parallel(ranked.into_iter().take(8), |(_, id)| {
            let input = id.to_string();
            self.lookup(&input).and_then(fetch).and_then(|bytes| {
                self.metadata(
                    &input,
                    std::str::from_utf8(&bytes).map_err(|_| ParseFailed)?,
                )
            })
        })?;
        for result in galleries {
            let m = match result {
                Ok(m) => m,
                Err(NotFound | ParseFailed) => continue,
                Err(e) => return Err(e),
            };
            candidates.push(PluginCandidate {
                language: m
                    .raw_tags
                    .iter()
                    .find_map(|t| t.strip_prefix("language:").map(str::to_owned)),
                tags_preview: m.raw_tags,
                provider: m.provider,
                external_id: m.external_id,
                extra_json: m.extra_json,
                title: m.title,
                title_jpn: m.title_jpn,
                category: m.category,
                page_count: m.page_count,
                posted_at: None,
            });
        }
        Ok(candidates)
    }
    fn lookup(&self, input: &str) -> ResultOf<PluginRequest> {
        let id = identifier(input)?;
        Ok(PluginRequest::get(format!(
            "https://ltn.gold-usergeneratedcontent.net/galleries/{id}.js"
        )))
    }
    fn metadata(&self, input: &str, body: &str) -> ResultOf<PluginMetadata> {
        let id = identifier(input)?;
        if body.trim().is_empty() {
            return Err(NotFound);
        }
        let data = body
            .trim()
            .strip_prefix("var galleryinfo")
            .and_then(|s| s.trim_start().strip_prefix('='))
            .ok_or(ParseFailed)?
            .trim()
            .trim_end_matches(';');
        let row: Value = serde_json::from_str(data).map_err(|_| ParseFailed)?;
        if row.is_null() || row.get("id").is_some_and(|v| numeric(v) != Some(id)) {
            return Err(NotFound);
        }
        let title = row["title"].as_str().ok_or(NotFound)?;
        let mut tags = vec![];
        for (list, key) in [
            ("artists", "artist"),
            ("groups", "group"),
            ("parodys", "parody"),
            ("characters", "character"),
            ("tags", "tag"),
        ] {
            for item in row[list].as_array().into_iter().flatten() {
                let name = item[key].as_str().ok_or(ParseFailed)?;
                let ns = if key != "tag" {
                    key
                } else if marked(&item["female"]) {
                    "female"
                } else if marked(&item["male"]) {
                    "male"
                } else {
                    "other"
                };
                tags.push(format!("{ns}:{name}"));
            }
        }
        if let Some(lang) = row["language"].as_str() {
            tags.push(format!("language:{lang}"))
        }
        Ok(PluginMetadata {
            provider: "hitomi".into(),
            external_id: id.to_string(),
            title: title.into(),
            title_jpn: row["japanese_title"].as_str().map(str::to_owned),
            category: row["type"].as_str().map(str::to_owned),
            page_count: row["files"]
                .as_array()
                .and_then(|a| a.len().try_into().ok()),
            raw_tags: tags,
            extra_json: None,
        })
    }
}

const INDEX: &str = "https://ltn.gold-usergeneratedcontent.net/galleriesindex";
// 两个阶段的输入分别限于 5 词和 8 个画廊。按输入顺序回收所有线程，避免提前返回遗漏 panic。
fn parallel<T: Send, R: Send>(
    items: impl IntoIterator<Item = T>,
    run: impl Fn(T) -> R + Sync,
) -> ResultOf<Vec<R>> {
    std::thread::scope(|scope| {
        let run = &run;
        let handles: Vec<_> = items
            .into_iter()
            .map(|item| std::thread::Builder::new().spawn_scoped(scope, move || run(item)))
            .collect();
        let joined: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.map_err(|_| Network)?.join().map_err(|_| Network))
            .collect();
        joined.into_iter().collect()
    })
}

const NODE_SIZE: usize = 464;
const B: usize = 16;

fn read_range(
    fetch: &(dyn Fn(PluginRequest) -> ResultOf<Vec<u8>> + Sync),
    base: &str,
    ext: &str,
    start: u64,
    len: usize,
) -> ResultOf<Vec<u8>> {
    let end = start.checked_add(len as u64 - 1).ok_or(ParseFailed)?;
    let bytes = fetch(PluginRequest::get(format!("{base}.{ext}")).with_range(start, end))?;
    if bytes.is_empty() || bytes.len() > len || (ext != "index" && bytes.len() != len) {
        return Err(ParseFailed);
    }
    Ok(bytes)
}

fn read<const N: usize>(data: &mut &[u8]) -> ResultOf<[u8; N]> {
    let (value, rest) = data.split_first_chunk().ok_or(ParseFailed)?;
    *data = rest;
    Ok(*value)
}
fn read_count(data: &mut &[u8]) -> ResultOf<usize> {
    i32::from_be_bytes(read(data)?)
        .try_into()
        .map_err(|_| ParseFailed)
}

enum Step {
    Found(u64, usize),
    Child(u64),
}

// 完整校验节点后才使用命中项，避免忽略损坏的尾部。
fn step(mut data: &[u8], key: &[u8]) -> ResultOf<Step> {
    let n = read_count(&mut data)?;
    if n > B {
        return Err(ParseFailed);
    }
    let mut keys = Vec::with_capacity(n);
    for _ in 0..n {
        let size = read_count(&mut data)?;
        if !(1..=32).contains(&size) {
            return Err(ParseFailed);
        }
        let (k, rest) = data.split_at_checked(size).ok_or(ParseFailed)?;
        keys.push(k);
        data = rest;
    }
    if read_count(&mut data)? != n || keys.windows(2).any(|w| w[0] >= w[1]) {
        return Err(ParseFailed);
    }
    let pos = keys.binary_search(&key);
    let mut next = Step::Child(0);
    for i in 0..n {
        let offset = u64::from_be_bytes(read(&mut data)?);
        let len = read_count(&mut data)?;
        if len < 4 || offset.checked_add(len as u64 - 1).is_none() {
            return Err(ParseFailed);
        }
        if pos == Ok(i) {
            next = Step::Found(offset, len)
        }
    }
    for i in 0..=B {
        let addr = u64::from_be_bytes(read(&mut data)?);
        if addr.checked_add(NODE_SIZE as u64 - 1).is_none() {
            return Err(ParseFailed);
        }
        if pos == Err(i) {
            next = Step::Child(addr)
        }
    }
    Ok(next)
}

fn lookup_key(
    fetch: &(dyn Fn(PluginRequest) -> ResultOf<Vec<u8>> + Sync),
    base: &str,
    root: &[u8],
    key: &[u8],
) -> ResultOf<Option<(u64, usize)>> {
    let mut next = step(root, key)?;
    for _ in 1..12 {
        let Step::Child(addr) = next else { break };
        if addr == 0 {
            return Ok(None);
        }
        next = step(&read_range(fetch, base, "index", addr, NODE_SIZE)?, key)?;
    }
    match next {
        Step::Found(offset, len) => Ok(Some((offset, len))),
        Step::Child(0) => Ok(None),
        Step::Child(_) => Err(ParseFailed),
    }
}

/// 按 FIPS 180-4 计算 Hitomi 索引使用的 SHA-256 摘要。
pub fn sha256(input: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut padded = input.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0)
    }
    padded.extend_from_slice(&(input.len() as u64).wrapping_mul(8).to_be_bytes());
    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (dst, b) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *dst = u32::from_be_bytes(*b);
        }
        for i in 16..64 {
            let x = w[i - 15];
            let y = w[i - 2];
            let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            [a, b, c, d, e, f, g, h] = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (dst, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *dst = dst.wrapping_add(v);
        }
    }
    let mut digest = [0; 32];
    for (chunk, value) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        chunk.copy_from_slice(&value.to_be_bytes());
    }
    digest
}
