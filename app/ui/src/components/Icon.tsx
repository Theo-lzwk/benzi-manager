import type { SVGProps } from "react";

import { materialIconPaths as paths } from "./materialIcons";

export function Icon({
  name,
  ...props
}: SVGProps<SVGSVGElement> & { name: keyof typeof paths }) {
  return (
    <svg
      aria-hidden="true"
      data-icon={name}
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="currentColor"
      stroke="none"
      {...props}
    >
      {props.children}
      <path d={paths[name]} />
    </svg>
  );
}
