import { useEffect } from "react";
import { create } from "zustand";
import { Icon } from "./icons";

interface Toast {
  id: number;
  text: string;
  tone: "info" | "error";
  action?: { label: string; run: () => void };
}

const useToasts = create<{ list: Toast[] }>(() => ({ list: [] }));
let nextId = 1;

const remove = (id: number) =>
  useToasts.setState(({ list }) => ({ list: list.filter((item) => item.id !== id) }));

export function toast(text: string, options: Partial<Pick<Toast, "tone" | "action">> = {}) {
  const item: Toast = { id: nextId++, text, tone: "info", ...options };
  useToasts.setState(({ list }) => ({ list: [...list.slice(-2), item] }));
}

export function Toasts() {
  const list = useToasts((state) => state.list);
  return (
    <div className="toasts" role="status">
      {list.map((item) => (
        <ToastItem key={item.id} item={item} />
      ))}
    </div>
  );
}

function ToastItem({ item }: { item: Toast }) {
  const { id, tone, action } = item;
  useEffect(() => {
    const timer = setTimeout(() => remove(id), tone === "error" || action ? 9000 : 4000);
    return () => clearTimeout(timer);
  }, [id, tone, action]);
  return (
    <div className={`toast toast--${tone}`}>
      <span>{item.text}</span>
      {action ? (
        <button
          type="button"
          className="link"
          onClick={() => {
            remove(id);
            action.run();
          }}
        >
          {action.label}
        </button>
      ) : null}
      <button type="button" className="toast__close" aria-label="关闭提示" onClick={() => remove(id)}>
        <Icon name="close" size={14} />
      </button>
    </div>
  );
}
