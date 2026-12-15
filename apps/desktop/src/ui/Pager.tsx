import { useState } from "react";
import { IconButton } from "./components";

const SIZES = [20, 50, 100];

/** 分页只影响显示。条目变少时自动退回最后一页。 */
export function usePager<T>(items: readonly T[]) {
  const [size, setSize] = useState(20);
  const [wanted, setPage] = useState(1);
  const pages = Math.max(1, Math.ceil(items.length / size));
  const page = Math.min(wanted, pages);
  const offset = (page - 1) * size;
  return {
    items: items.slice(offset, offset + size),
    offset,
    page,
    pages,
    size,
    total: items.length,
    setPage,
    setSize: (next: number) => {
      setSize(next);
      setPage(1);
    },
  };
}

export function Pager({
  pager: { page, pages, size, total, setPage, setSize },
}: {
  pager: Omit<ReturnType<typeof usePager>, "items">;
}) {
  return (
    <nav className="pager" aria-label="分页">
      <span>共 {total} 条</span>
      <IconButton icon="back" label="上一页" disabled={page === 1} onClick={() => setPage(page - 1)} />
      <span aria-live="polite" aria-label={`第 ${page} 页，共 ${pages} 页`}>
        {page} / {pages}
      </span>
      <IconButton
        icon="forward"
        label="下一页"
        disabled={page === pages}
        onClick={() => setPage(page + 1)}
      />
      <select
        className="input"
        aria-label="每页条数"
        value={size}
        onChange={(event) => setSize(Number(event.target.value))}
      >
        {SIZES.map((value) => (
          <option key={value} value={value}>
            {value} 条/页
          </option>
        ))}
      </select>
    </nav>
  );
}
