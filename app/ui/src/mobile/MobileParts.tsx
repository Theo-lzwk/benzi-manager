import type { ComponentProps, ReactNode } from "react";
import { IconButton } from "./Icon";

export function BackButton(
  props: Omit<ComponentProps<typeof IconButton>, "icon">,
) {
  return <IconButton icon="返回" className="icon backButton" {...props} />;
}

export function PageHeader({
  className,
  children,
  ...back
}: ComponentProps<typeof BackButton> & { children: ReactNode }) {
  return (
    <header className={className}>
      {back.onClick && <BackButton {...back} />}
      {children}
    </header>
  );
}

export function Cover({
  src,
  onError,
  fallback,
  children,
}: {
  src?: string;
  onError?: () => void;
  fallback: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="cover">
      {src ? (
        <img
          loading="lazy"
          decoding="async"
          alt=""
          draggable={false}
          src={src}
          onError={onError}
        />
      ) : (
        fallback
      )}
      {children}
    </div>
  );
}
