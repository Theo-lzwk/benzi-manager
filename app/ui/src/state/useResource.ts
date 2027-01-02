import { useCallback, useEffect, useState } from "react";
import { toIpcError, type IpcError } from "../ipc";
import { whenActive } from "../ipc/desktop";
import { useFeedback } from "./feedback";

interface Resource<T> {
  value?: T;
  error?: IpcError;
  failed?: { load: () => Promise<T>; attempt: number; refresh: number };
}

export function useResource<T>(
  load: () => Promise<T>,
  refresh = 0,
  schedule?: (run: () => Promise<void>) => void,
) {
  const [state, setState] = useState<Resource<T>>({});
  const [attempt, setAttempt] = useState(0);
  const { report } = useFeedback();

  useEffect(() => {
    let active = true;
    async function run() {
      if (!active) return;
      try {
        const value = await load();
        if (active) setState({ value });
      } catch (error) {
        if (!active) return;
        setState({
          error: toIpcError(error),
          failed: { load, attempt, refresh },
        });
        report(error);
      }
    }
    if (schedule) schedule(run);
    else whenActive(() => void run());
    return () => {
      active = false;
    };
  }, [load, refresh, attempt, report, schedule]);

  const reload = useCallback(() => setAttempt((value) => value + 1), []);
  const update = useCallback((edit: (value: T) => T) => {
    setState((previous) =>
      previous.value === undefined
        ? previous
        : { ...previous, value: edit(previous.value) },
    );
  }, []);
  const currentError =
    state.failed?.load === load &&
    state.failed.attempt === attempt &&
    state.failed.refresh === refresh
      ? state.error
      : undefined;
  return { ...state, currentError, reload, update };
}
