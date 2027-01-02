import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import {
  ApiError,
  type Api,
  type Identity,
  type LibraryRefreshStatus,
} from "./api";

const DEFAULT_POLL_DELAYS_MS = [400, 800, 1500, 2000] as const;
const DEFAULT_MAX_POLLS = 24;

type RefreshPhase = "idle" | "scanning" | "refreshing" | "timeout";

type PendingOutcome = {
  token: number;
  epoch: number;
  successMessage: string;
  failureMessage: string;
  warning: boolean;
};

type BannerContent = {
  success: boolean;
  phase: RefreshPhase;
  notice: string;
  noticeKind: "status" | "alert";
  recheckJobs: number[] | null;
  recheckLabel: string;
};

type ScopedBanner = BannerContent & {
  epoch: number;
};

const IDLE_CONTENT: BannerContent = {
  success: false,
  phase: "idle",
  notice: "",
  noticeKind: "status",
  recheckJobs: null,
  recheckLabel: "",
};

// 状态响应只能用于触发时的那一批任务，旧端缺少计数则仅提示刷新成功。
function checkJobIds(status: LibraryRefreshStatus, requested: number[]) {
  const jobs = new Set(status.jobIds);
  if (
    !requested.length ||
    jobs.size !== requested.length ||
    !requested.every((id) => jobs.has(id))
  )
    throw new ApiError(409, "refresh_jobs", "扫描任务不匹配，请重新查看", 0);
}

function waitWithAbort(ms: number, signal: AbortSignal) {
  return new Promise<boolean>((resolve) => {
    if (signal.aborted) {
      resolve(false);
      return;
    }
    const onAbort = () => {
      window.clearTimeout(timer);
      resolve(false);
    };
    const timer = window.setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve(true);
    }, ms);
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

export function useLibraryRefresh({
  api,
  identity,
  hidden,
  session,
  allowScan = true,
  onInvalidateOthers,
  onRequestListReload,
  pollDelaysMs = DEFAULT_POLL_DELAYS_MS,
  maxPolls = DEFAULT_MAX_POLLS,
}: {
  api: Api;
  identity?: Identity;
  hidden?: boolean;
  session?: number;
  allowScan?: boolean;
  onInvalidateOthers?: () => void;
  onRequestListReload: () => number;
  pollDelaysMs?: readonly number[];
  maxPolls?: number;
}) {
  const subscribeCapabilities = useCallback(
    (listener: () => void) =>
      api.onCapabilitiesChanged?.(listener) ?? (() => {}),
    [api],
  );
  const canServerScan = useSyncExternalStore(
    subscribeCapabilities,
    () => api.supportsLibraryRefresh?.() === true,
  );
  const canScan =
    allowScan &&
    api.canWrite?.() !== false &&
    identity?.role === "admin" &&
    canServerScan;

  const isHidden = !!hidden;
  const [scope, setScope] = useState(() => ({
    api,
    session,
    hidden: isHidden,
    epoch: 0,
  }));
  if (
    scope.api !== api ||
    scope.session !== session ||
    scope.hidden !== isHidden
  ) {
    setScope({
      api,
      session,
      hidden: isHidden,
      epoch: scope.epoch + 1,
    });
  }
  const activeEpoch = scope.epoch;

  const [rawBanner, setRawBanner] = useState<ScopedBanner>({
    ...IDLE_CONTENT,
    epoch: 0,
  });

  const runtimeRef = useRef<{
    mounted: boolean;
    inFlightEpoch: number;
    attempt: number;
    controller: AbortController | null;
    pending: PendingOutcome | null;
    epoch: number;
    hidden: boolean;
    onInvalidateOthers?: () => void;
    onRequestListReload: () => number;
  }>({
    mounted: true,
    inFlightEpoch: -1,
    attempt: 0,
    controller: null,
    pending: null,
    epoch: activeEpoch,
    hidden: isHidden,
    onInvalidateOthers,
    onRequestListReload,
  });

  useEffect(() => {
    const rt = runtimeRef.current;
    rt.onInvalidateOthers = onInvalidateOthers;
    rt.onRequestListReload = onRequestListReload;
  }, [onInvalidateOthers, onRequestListReload]);

  useEffect(() => {
    const rt = runtimeRef.current;
    rt.mounted = true;
    return () => {
      rt.mounted = false;
      rt.attempt++;
      rt.controller?.abort();
      rt.controller = null;
      rt.inFlightEpoch = -1;
      rt.pending = null;
    };
  }, []);

  useEffect(() => {
    const rt = runtimeRef.current;
    const epochChanged = rt.epoch !== activeEpoch;
    rt.epoch = activeEpoch;
    rt.hidden = isHidden;
    if (isHidden || epochChanged) {
      rt.attempt++;
      rt.controller?.abort();
      rt.controller = null;
      rt.inFlightEpoch = -1;
      rt.pending = null;
    }
  }, [activeEpoch, isHidden]);

  const banner: BannerContent =
    !isHidden && rawBanner.epoch === activeEpoch ? rawBanner : IDLE_CONTENT;

  const setBanner = useCallback(
    (patch: Partial<BannerContent>, epoch = activeEpoch) => {
      setRawBanner((prev) => {
        const base = prev.epoch === epoch ? prev : IDLE_CONTENT;
        return { ...base, success: false, ...patch, epoch };
      });
    },
    [activeEpoch],
  );

  useEffect(() => {
    if (!banner.success) return;
    const timer = window.setTimeout(() => {
      setRawBanner((current) =>
        current === banner ? { ...IDLE_CONTENT, epoch: activeEpoch } : current,
      );
    }, 500);
    return () => window.clearTimeout(timer);
  }, [activeEpoch, banner]);

  const isCurrent = useCallback(
    (attemptId: number, startEpoch: number, signal: AbortSignal) => {
      const rt = runtimeRef.current;
      return (
        api.isCurrent?.() !== false &&
        rt.mounted &&
        !rt.hidden &&
        attemptId === rt.attempt &&
        rt.epoch === startEpoch &&
        !signal.aborted
      );
    },
    [api],
  );

  const clearOnUnauthorized = useCallback((epoch: number) => {
    const rt = runtimeRef.current;
    rt.attempt++;
    rt.controller?.abort();
    rt.controller = null;
    rt.inFlightEpoch = -1;
    rt.pending = null;
    setRawBanner({ ...IDLE_CONTENT, epoch });
  }, []);

  const startListReload = useCallback(
    (
      epoch: number,
      successMessage: string,
      failureMessage: string,
      warning = false,
    ) => {
      const rt = runtimeRef.current;
      rt.onInvalidateOthers?.();
      const token = rt.onRequestListReload();
      rt.pending = { token, epoch, successMessage, failureMessage, warning };
      setBanner({ phase: "refreshing" }, epoch);
    },
    [setBanner],
  );

  const handleRequestError = useCallback(
    (
      err: unknown,
      epoch: number,
      opts: {
        fallbackMessage: string;
        retainJobs?: number[];
      },
    ) => {
      const rt = runtimeRef.current;
      if (err instanceof ApiError) {
        if (err.status === 401) {
          clearOnUnauthorized(epoch);
          return;
        }
        if (!opts.retainJobs && (err.status === 501 || err.status === 404)) {
          setBanner(
            {
              noticeKind: "status",
              notice: "正在刷新列表…",
              recheckJobs: null,
              recheckLabel: "",
            },
            epoch,
          );
          startListReload(epoch, "刷新成功", "刷新列表失败，请重试");
          return;
        }
        rt.inFlightEpoch = -1;
        setBanner(
          {
            phase: "idle",
            noticeKind: "alert",
            notice: err.message || opts.fallbackMessage,
            recheckJobs: opts.retainJobs ?? null,
            recheckLabel: opts.retainJobs ? "重新查看" : "",
          },
          epoch,
        );
        return;
      }
      rt.inFlightEpoch = -1;
      setBanner(
        {
          phase: "idle",
          noticeKind: "alert",
          notice: opts.retainJobs
            ? "网络连接中断，无法获取扫描进度"
            : "网络连接中断，请稍后重试",
          recheckJobs: opts.retainJobs ?? null,
          recheckLabel: opts.retainJobs ? "重新查看" : "",
        },
        epoch,
      );
    },
    [clearOnUnauthorized, setBanner, startListReload],
  );

  const handleTerminalStatus = useCallback(
    (status: LibraryRefreshStatus, epoch: number) => {
      const rt = runtimeRef.current;
      if (status.state === "failed") {
        rt.inFlightEpoch = -1;
        setBanner(
          {
            phase: "idle",
            noticeKind: "alert",
            notice: "目录扫描失败，请检查电脑端资料库",
            recheckJobs: null,
            recheckLabel: "",
          },
          epoch,
        );
        return;
      }
      const warning =
        status.state === "partial_failure"
          ? "部分目录扫描失败，已刷新可用作品"
          : status.rootsOffline > 0
            ? "部分目录离线，已刷新可用作品"
            : "";
      const count = status.addedWorks;
      const successMessage =
        typeof count === "number" &&
        Number.isSafeInteger(count) &&
        count > 0 &&
        status.state === "done" &&
        status.failedJobs === 0 &&
        status.completedJobs === status.totalJobs &&
        status.totalJobs > 0 &&
        status.totalJobs === new Set(status.jobIds).size
          ? "新增 " + count + " 部作品"
          : "刷新成功";
      setBanner(
        {
          noticeKind: "status",
          notice: "扫描完成，正在刷新列表…",
          recheckJobs: null,
          recheckLabel: "",
        },
        epoch,
      );
      startListReload(
        epoch,
        warning || successMessage,
        "扫描已完成，但刷新列表失败，请重试",
        !!warning,
      );
    },
    [setBanner, startListReload],
  );

  const pollJobs = useCallback(
    async (
      jobIds: number[],
      attemptId: number,
      startApi: Api,
      startEpoch: number,
      signal: AbortSignal,
    ) => {
      for (let step = 0; step < maxPolls; step++) {
        const delay =
          pollDelaysMs[Math.min(step, pollDelaysMs.length - 1)] ?? 2000;
        const waited = await waitWithAbort(delay, signal);
        if (!waited || !isCurrent(attemptId, startEpoch, signal)) return;
        try {
          const status = await startApi.getLibraryRefreshStatus(jobIds, signal);
          if (!isCurrent(attemptId, startEpoch, signal)) return;
          checkJobIds(status, jobIds);
          if (status.state === "queued" || status.state === "running") {
            continue;
          }
          handleTerminalStatus(status, startEpoch);
          return;
        } catch (err) {
          if (!isCurrent(attemptId, startEpoch, signal)) return;
          handleRequestError(err, startEpoch, {
            fallbackMessage: "查询扫描进度失败",
            retainJobs: jobIds,
          });
          return;
        }
      }
      if (!isCurrent(attemptId, startEpoch, signal)) return;
      runtimeRef.current.inFlightEpoch = -1;
      setBanner(
        {
          phase: "timeout",
          noticeKind: "status",
          notice: "扫描耗时较长，仍在后台进行",
          recheckJobs: jobIds,
          recheckLabel: "仍在扫描，点此重新查看",
        },
        startEpoch,
      );
    },
    [
      handleRequestError,
      handleTerminalStatus,
      isCurrent,
      maxPolls,
      pollDelaysMs,
      setBanner,
    ],
  );

  const trigger = useCallback(async () => {
    const rt = runtimeRef.current;
    const startEpoch = activeEpoch;
    if (rt.hidden || rt.inFlightEpoch === startEpoch) return;
    rt.inFlightEpoch = startEpoch;
    rt.pending = null;
    rt.controller?.abort();
    const controller = new AbortController();
    rt.controller = controller;
    const attemptId = ++rt.attempt;
    const startApi = api;

    if (!canScan) {
      setBanner(
        {
          noticeKind: "status",
          notice: "正在刷新列表…",
          recheckJobs: null,
          recheckLabel: "",
        },
        startEpoch,
      );
      startListReload(startEpoch, "刷新成功", "刷新列表失败，请重试");
      return;
    }

    setBanner(
      {
        phase: "scanning",
        noticeKind: "status",
        notice: "扫描中…",
        recheckJobs: null,
        recheckLabel: "",
      },
      startEpoch,
    );
    try {
      const status = await startApi.triggerLibraryRefresh(controller.signal);
      if (!isCurrent(attemptId, startEpoch, controller.signal)) return;
      if (
        status.state === "done" ||
        status.state === "partial_failure" ||
        status.state === "failed"
      ) {
        handleTerminalStatus(status, startEpoch);
        return;
      }
      if (!status.jobIds.length)
        throw new ApiError(409, "refresh_jobs", "未取得扫描任务，请重试", 0);
      await pollJobs(
        [...new Set(status.jobIds)],
        attemptId,
        startApi,
        startEpoch,
        controller.signal,
      );
    } catch (err) {
      if (!isCurrent(attemptId, startEpoch, controller.signal)) return;
      handleRequestError(err, startEpoch, {
        fallbackMessage: "刷新失败，请稍后重试",
      });
    }
  }, [
    activeEpoch,
    api,
    canScan,
    handleRequestError,
    handleTerminalStatus,
    isCurrent,
    pollJobs,
    setBanner,
    startListReload,
  ]);

  const recheck = useCallback(async () => {
    const rt = runtimeRef.current;
    const startEpoch = activeEpoch;
    const jobs = banner.recheckJobs;
    if (rt.hidden || rt.inFlightEpoch === startEpoch) return;
    if (!jobs?.length) {
      const pending = rt.pending;
      if (!pending || pending.epoch !== startEpoch) return;
      rt.inFlightEpoch = startEpoch;
      setBanner(
        { noticeKind: "status", notice: "正在刷新列表…", recheckLabel: "" },
        startEpoch,
      );
      startListReload(
        startEpoch,
        pending.successMessage,
        pending.failureMessage,
        pending.warning,
      );
      return;
    }
    rt.inFlightEpoch = startEpoch;
    rt.controller?.abort();
    const controller = new AbortController();
    rt.controller = controller;
    const attemptId = ++rt.attempt;
    const startApi = api;
    setBanner(
      {
        phase: "scanning",
        noticeKind: "status",
        notice: "扫描中…",
        recheckJobs: null,
        recheckLabel: "",
      },
      startEpoch,
    );
    try {
      const status = await startApi.getLibraryRefreshStatus(
        jobs,
        controller.signal,
      );
      if (!isCurrent(attemptId, startEpoch, controller.signal)) return;
      checkJobIds(status, jobs);
      if (status.state === "queued" || status.state === "running") {
        await pollJobs(
          jobs,
          attemptId,
          startApi,
          startEpoch,
          controller.signal,
        );
      } else {
        handleTerminalStatus(status, startEpoch);
      }
    } catch (err) {
      if (!isCurrent(attemptId, startEpoch, controller.signal)) return;
      handleRequestError(err, startEpoch, {
        fallbackMessage: "查询扫描进度失败",
        retainJobs: jobs,
      });
    }
  }, [
    activeEpoch,
    api,
    banner.recheckJobs,
    handleRequestError,
    handleTerminalStatus,
    isCurrent,
    pollJobs,
    setBanner,
    startListReload,
  ]);

  const onListSettled = useCallback(
    (token: number, ok: boolean) => {
      const rt = runtimeRef.current;
      const pending = rt.pending;
      if (!pending || pending.token !== token || pending.epoch !== rt.epoch)
        return;
      if (ok) rt.pending = null;
      rt.inFlightEpoch = -1;
      setBanner(
        {
          phase: "idle",
          noticeKind: ok ? "status" : "alert",
          success: ok && !pending.warning,
          recheckLabel: ok ? "" : "重试列表",
          notice: ok ? pending.successMessage : pending.failureMessage,
        },
        pending.epoch,
      );
    },
    [setBanner],
  );

  const dismiss = useCallback(() => {
    if (runtimeRef.current.inFlightEpoch === activeEpoch) return;
    runtimeRef.current.pending = null;
    setRawBanner({ ...IDLE_CONTENT, epoch: activeEpoch });
  }, [activeEpoch]);

  const busy = banner.phase === "scanning" || banner.phase === "refreshing";
  const menuLabel =
    banner.phase === "scanning"
      ? "扫描中…"
      : banner.phase === "refreshing"
        ? "刷新中…"
        : canScan
          ? "刷新"
          : "刷新列表";
  const menuDescription = canScan
    ? "扫描电脑资料库并刷新当前书架"
    : allowScan
      ? "仅刷新已入库作品列表"
      : "仅刷新当前列表";

  return {
    canScan,
    phase: banner.phase,
    busy,
    menuLabel,
    menuDescription,
    success: banner.success,
    notice: banner.notice,
    noticeKind: banner.noticeKind,
    recheckLabel: banner.recheckLabel,
    trigger,
    recheck,
    dismiss,
    onListSettled,
  };
}
