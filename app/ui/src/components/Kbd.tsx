export function Kbd({ keys }: { keys: string }) {
  return (
    <span className="shortcut" aria-hidden="true">
      {keys.split(" ").map((key) => (
        <kbd key={key}>{key}</kbd>
      ))}
    </span>
  );
}
