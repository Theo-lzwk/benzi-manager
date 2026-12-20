import { Resource, useMobile } from "./shared";
export function CollectionsView({
  choose,
}: {
  choose: (c: { id: number; name: string }) => void;
}) {
  const { api } = useMobile();
  return (
    <Resource load={api.listCollections}>
      {({ items }) =>
        items.length ? (
          <section className="options">
            {items.map((c) => (
              <button className="line" key={c.id} onClick={() => choose(c)}>
                {c.name}
                <span>›</span>
              </button>
            ))}
          </section>
        ) : (
          <p>暂无智能合集</p>
        )
      }
    </Resource>
  );
}
