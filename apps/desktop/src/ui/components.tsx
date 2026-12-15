import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type ReactNode,
  type SubmitEvent,
} from "react";
import { toBackendError } from "../platform/types";
import { Icon, type IconName } from "./icons";

type ButtonProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "className">;

export function Button({
  variant = "secondary",
  size = "md",
  type = "button",
  ...rest
}: ButtonProps & { variant?: "primary" | "secondary" | "danger"; size?: "md" | "sm" }) {
  return <button type={type} className={`btn btn--${variant} btn--${size}`} {...rest} />;
}

export function IconButton({ label, icon, ...rest }: ButtonProps & { label: string; icon: IconName }) {
  return (
    <button type="button" className="iconbtn" aria-label={label} title={label} {...rest}>
      <Icon name={icon} size={17} />
    </button>
  );
}

export type Tone = "neutral" | "ok" | "busy" | "warn" | "danger";

export function Badge({ tone = "neutral", children }: { tone?: Tone; children: ReactNode }) {
  return <span className={`badge badge--${tone}`}>{children}</span>;
}

export function Page({
  title,
  subtitle,
  actions,
  fill,
  children,
}: {
  title: string;
  subtitle?: ReactNode;
  actions?: ReactNode;
  /** 列表页占满窗口高度，表格自己滚动。 */
  fill?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={fill ? "page page--fill" : "page"}>
      <header className="page__head">
        <div>
          <h1>{title}</h1>
          {subtitle ? <p>{subtitle}</p> : null}
        </div>
        {actions ? <div className="page__actions">{actions}</div> : null}
      </header>
      {children}
    </div>
  );
}

export function Notice({
  tone = "danger",
  children,
  action,
}: {
  tone?: "danger" | "warn" | "info";
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className={`notice notice--${tone}`} role={tone === "danger" ? "alert" : undefined}>
      {tone === "info" ? null : <Icon name="alert" size={17} />}
      <div>{children}</div>
      {action}
    </div>
  );
}

export interface ControlProps {
  id: string;
  "aria-describedby": string | undefined;
  "aria-invalid": true | undefined;
}

export function Field({
  label,
  hint,
  error,
  children,
}: {
  label: string;
  hint?: ReactNode;
  error?: string | null;
  children: (control: ControlProps) => ReactNode;
}) {
  const id = useId();
  const note = error ?? hint;
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {children({
        id,
        "aria-describedby": note ? `${id}-note` : undefined,
        "aria-invalid": error ? true : undefined,
      })}
      {note ? (
        <div id={`${id}-note`} className={error ? "field__error" : "field__hint"}>
          {note}
        </div>
      ) : null}
    </div>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <label className="switch">
      <input
        type="checkbox"
        role="switch"
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span>{label}</span>
    </label>
  );
}

/** 原生模态弹窗：焦点限制、Esc 关闭和关闭后焦点还原都由浏览器处理。 */
export function Dialog({
  title,
  onClose,
  wide,
  split,
  children,
}: {
  title: string;
  onClose: () => void;
  wide?: boolean;
  /** 左右两栏。窗口窄时上下排列。 */
  split?: boolean;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  useLayoutEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    // React 的 autoFocus 在弹窗打开之前就执行了，不起作用，所以用自己的标记。
    dialog?.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    // 从页面移除之前先关闭，浏览器才会把焦点还给打开它的按钮。
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className={split ? "dialog dialog--split" : wide ? "dialog dialog--wide" : "dialog"}
      aria-labelledby={titleId}
      onCancel={(event) => {
        // 文件选择框等子元素的 cancel 会冒泡上来，只处理弹窗自己的。
        if (event.target !== event.currentTarget) return;
        event.preventDefault();
        onClose();
      }}
    >
      <header className="dialog__head">
        <h2 id={titleId}>{title}</h2>
        <IconButton label="关闭" icon="close" onClick={onClose} />
      </header>
      {children}
    </dialog>
  );
}

/** 弹窗里的表单：提交期间禁用按钮，失败时把原因留在弹窗里。 */
export function DialogForm({
  submitLabel,
  onSubmit,
  onClose,
  disabled,
  danger,
  extra,
  aside,
  children,
}: {
  submitLabel: string;
  /** 返回 false 表示表单有错，已经自行显示。 */
  onSubmit: (form: HTMLFormElement) => Promise<boolean | void>;
  onClose: () => void;
  disabled?: boolean;
  danger?: boolean;
  /** 底部左侧的附加操作。 */
  extra?: ReactNode;
  /** 表单旁边的只读内容，配合 Dialog 的 split。 */
  aside?: ReactNode;
  children: ReactNode;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      if ((await onSubmit(form)) !== false) onClose();
    } catch (reason) {
      setError(toBackendError(reason).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <form className="dialog__form" noValidate onSubmit={submit}>
      {aside ? (
        <div className="dialog__columns">
          <div className="dialog__body">{children}</div>
          {aside}
        </div>
      ) : (
        <div className="dialog__body">{children}</div>
      )}
      {error ? <Notice>{error}</Notice> : null}
      <footer className="dialog__foot">
        {extra ? <div className="dialog__extra">{extra}</div> : null}
        <Button onClick={onClose}>取消</Button>
        <Button type="submit" variant={danger ? "danger" : "primary"} disabled={busy || disabled}>
          {submitLabel}
        </Button>
      </footer>
    </form>
  );
}

export function ConfirmDialog({
  title,
  confirmLabel,
  onConfirm,
  onClose,
  children,
}: {
  title: string;
  confirmLabel: string;
  onConfirm: () => Promise<void>;
  onClose: () => void;
  children: ReactNode;
}) {
  return (
    <Dialog title={title} onClose={onClose}>
      <DialogForm danger submitLabel={confirmLabel} onSubmit={onConfirm} onClose={onClose}>
        {children}
      </DialogForm>
    </Dialog>
  );
}

/** 校验失败时把焦点移到出错的输入框。 */
export function focusField(form: HTMLFormElement, name: string) {
  const control = form.elements.namedItem(name);
  if (control instanceof HTMLElement) control.focus();
}

export function SelectAll({
  label,
  selected,
  total,
  onChange,
}: {
  label: string;
  selected: number;
  total: number;
  onChange: (all: boolean) => void;
}) {
  return (
    <input
      type="checkbox"
      aria-label={label}
      checked={total > 0 && selected === total}
      disabled={total === 0}
      ref={(input) => {
        if (input) input.indeterminate = selected > 0 && selected < total;
      }}
      onChange={(event) => onChange(event.target.checked)}
    />
  );
}
