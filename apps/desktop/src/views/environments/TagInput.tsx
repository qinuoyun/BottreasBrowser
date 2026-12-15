import { useState, type KeyboardEvent } from "react";
import type { ControlProps } from "../../ui/components";
import { Icon } from "../../ui/icons";

/** 回车或逗号添加标签；输入框为空时退格删除最后一个。 */
export function TagInput({
  control,
  tags,
  suggestions,
  onChange,
}: {
  control: ControlProps;
  tags: string[];
  suggestions: string[];
  onChange: (tags: string[]) => void;
}) {
  const [text, setText] = useState("");
  const listId = `${control.id}-list`;

  function add(value: string) {
    const added = value.split(/[,，]/).map((tag) => tag.trim()).filter(Boolean);
    if (added.length) onChange([...new Set([...tags, ...added])]);
    setText("");
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    // 输入法选字时的回车不算。
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Enter" && text.trim()) {
      event.preventDefault();
      add(text);
    } else if (event.key === "Backspace" && !text) {
      onChange(tags.slice(0, -1));
    }
  }

  return (
    <div className="taginput">
      {tags.map((tag) => (
        <span key={tag} className="tag">
          {tag}
          <button
            type="button"
            aria-label={`移除标签 ${tag}`}
            onClick={() => onChange(tags.filter((item) => item !== tag))}
          >
            <Icon name="close" size={11} />
          </button>
        </span>
      ))}
      <input
        {...control}
        list={listId}
        value={text}
        placeholder={tags.length ? "" : "输入后按回车"}
        onChange={({ target }) => (/[,，]/.test(target.value) ? add(target.value) : setText(target.value))}
        onKeyDown={onKeyDown}
        onBlur={() => add(text)}
      />
      <datalist id={listId}>
        {suggestions
          .filter((tag) => !tags.includes(tag))
          .map((tag) => (
            <option key={tag} value={tag} />
          ))}
      </datalist>
    </div>
  );
}
