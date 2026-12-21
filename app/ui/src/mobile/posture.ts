import { useEffect, useState } from "react";
function posture() {
  const { innerWidth: w, innerHeight: h } = window;
  if (Math.min(w, h) < 600) return w > h ? "outer-landscape" : "outer-portrait";
  return w > h ? "inner-landscape" : "inner-portrait";
}
export function usePosture() {
  const [value, set] = useState(posture);
  useEffect(() => {
    const resize = () => set(posture());
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);
  return value;
}
