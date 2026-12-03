import { useCallback, useEffect, useState } from "react";
import { toIpcError, type IpcError } from "../ipc";
import { useFeedback } from "./feedback";

interface Resource<T> {
  value?: T;
  error?: IpcError;
}

export function useResource<T>(load: () => Promise<T>, refresh = 0) {
  const [state, setState] = useState<Resource<T>>({});
  const [attempt, setAttempt] = useState(0);
  const { report } = useFeedback();

  useEffect(() => {
    let active = true;
    void load().then(
      (value) => {
        if (active) setState({ value });
      },
      (error: unknown) => {
        if (!active) return;
        setState((previous) => ({ ...previous, error: toIpcError(error) }));
        report(error);
      },
    );
    return () => {
      active = false;
    };
  }, [load, refresh, attempt, report]);

  const reload = useCallback(() => setAttempt((value) => value + 1), []);
  const update = useCallback((edit: (value: T) => T) => {
    setState((previous) =>
      previous.value === undefined
        ? previous
        : { ...previous, value: edit(previous.value) },
    );
  }, []);
  return { ...state, reload, update };
}
