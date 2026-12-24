"""读取、检查和应用 kernel/patches。

补丁文件名是 NNNN-说明.patch。diff 之前是四项头部，用来说明补丁只做了什么：

    标题: 一句话
    目的: 为什么需要
    影响文件: 每行一个路径，缩进两格
    验证: 做过哪些检查，有没有编译过
"""

import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path
from typing import NamedTuple

FIELDS = ("标题", "目的", "影响文件", "验证")
STATE = ".bottreas-patches.json"


class Patch(NamedTuple):
    path: Path
    title: str
    verified: str
    files: tuple[str, ...]  # 补丁之后存在或被删除的全部路径
    created: tuple[str, ...]  # 其中由补丁新建的
    sha256: str


def parse(path: Path) -> Patch:
    data = path.read_bytes()
    text = data.decode("utf-8")
    head, marker, diff = text.partition("\ndiff --git ")
    if not marker:
        raise ValueError(f"{path.name} 没有 git 格式的 diff")
    fields = _fields(head, path.name)
    declared = tuple(fields["影响文件"].split())
    files, created = _diff_files("diff --git " + diff)
    if sorted(declared) != sorted(files):
        raise ValueError(
            f"{path.name} 声明的文件与 diff 不一致："
            f"{sorted(set(declared) ^ set(files))}"
        )
    return Patch(
        path, fields["标题"], fields["验证"], files, created,
        hashlib.sha256(data).hexdigest(),
    )


def _fields(head: str, name: str) -> dict[str, str]:
    fields: dict[str, str] = {}
    current = None
    for line in head.splitlines():
        match = re.match(r"(\S+?): ?(.*)", line)
        if match and match[1] in FIELDS:
            current = match[1]
            fields[current] = match[2]
        elif current:
            fields[current] += "\n" + line.strip()
    missing = [field for field in FIELDS if not fields.get(field, "").strip()]
    if missing:
        raise ValueError(f"{name} 的头部缺少：{'、'.join(missing)}")
    return {key: value.strip() for key, value in fields.items()}


def _diff_files(diff: str) -> tuple[tuple[str, ...], tuple[str, ...]]:
    files, created = [], []
    for block in re.split(r"(?m)^(?=diff --git )", diff):
        match = re.match(r"diff --git a/(\S+) b/(\S+)\n", block)
        if not match:
            continue
        if match[1] != match[2]:
            raise ValueError(f"不支持改名：{match[1]} -> {match[2]}")
        files.append(match[2])
        if re.search(r"(?m)^new file mode ", block.partition("\n@@")[0]):
            created.append(match[2])
    return tuple(files), tuple(created)


def load(directory: Path) -> list[Patch]:
    paths = sorted(directory.glob("*.patch"))
    if not paths:
        raise ValueError(f"{directory} 里没有补丁")
    for number, path in enumerate(paths, 1):
        if not re.fullmatch(rf"{number:04d}-[a-z0-9-]+\.patch", path.name):
            raise ValueError(f"补丁序号应连续，第 {number} 个是 {path.name}")
    return [parse(path) for path in paths]


def needed_files(patches: list[Patch]) -> list[str]:
    """应用全部补丁之前源码里必须已有的文件。"""
    needed: list[str] = []
    created: set[str] = set()
    for patch in patches:
        for file in patch.files:
            if file not in created and file not in patch.created and file not in needed:
                needed.append(file)
        created |= set(patch.created)
    return needed


def apply(src: Path, patches: list[Patch]) -> list[Patch]:
    """按顺序应用尚未应用的补丁并返回它们。

    每成功一个就记录一次，中断后可以接着来。已应用的补丁内容变了就报错，
    因为源码里留着旧内容。
    """
    state_file = src / STATE
    done = json.loads(state_file.read_text("utf-8")) if state_file.exists() else []
    if len(done) > len(patches):
        raise ValueError("源码上的补丁比现在的多，需要重新取源码")
    for record, patch in zip(done, patches):
        if record[:2] != [patch.path.name, patch.sha256]:
            raise ValueError(f"{record[0]} 应用后又改过，需要重新取源码")
    applied = []
    for patch in patches[len(done):]:
        for extra in (["--check"], []):
            result = subprocess.run(
                # 源码目录可能在另一个 git 仓库里面，那时 git apply 会按外层
                # 仓库解释路径并悄悄跳过，所以禁止它向上寻找仓库。
                ["git", "-c", "core.autocrlf=false", "apply",
                 "--whitespace=nowarn", *extra, str(patch.path.resolve())],
                cwd=src, capture_output=True, text=True, encoding="utf-8",
                env=_env(src),
            )
            if result.returncode:
                raise ValueError(f"{patch.path.name} 无法应用：\n{result.stderr.strip()}")
        done.append([patch.path.name, patch.sha256, patch.files])
        state_file.write_text(json.dumps(done, indent=1), "utf-8")
        applied.append(patch)
    return applied


def update(src: Path, patches: list[Patch], tag: str) -> list[str]:
    """让已经打过旧补丁的源码与现在的补丁一致，返回改写的文件。用于接着编译。

    从源码仓库的 tag 取出原始文件，重新打一遍全部补丁，只改写内容不同的文件：
    ninja 按修改时间判断，没变的文件不会重新编译。
    """
    state_file = src / STATE
    if not state_file.exists():
        raise ValueError(f"{src} 没有打过补丁，需要重新取源码")
    files = sorted({file for patch in patches for file in patch.files})
    # 早期的记录没有第三项。
    before = {file for record in json.loads(state_file.read_text("utf-8"))
              for names in record[2:] for file in names}
    if gone := sorted(before - set(files)):
        raise ValueError(f"这些文件不再由补丁修改，需要重新取源码：{gone}")
    if renamed := [file for file in files if file.endswith((".grd", ".grdp", ".xtb"))]:
        raise ValueError(f"界面文字已经改过名，不能只更新补丁：{renamed}")
    changed = []
    with tempfile.TemporaryDirectory() as tmp:
        clean = Path(tmp) / "src"
        clean.mkdir()
        for file in needed_files(patches):
            repo_dir = src
            git_ref = f"{tag}:{file}"
            if file.startswith("third_party/webrtc/") and (src / "third_party/webrtc/.git").exists():
                repo_dir = src / "third_party/webrtc"
                git_ref = f"HEAD:{file[len('third_party/webrtc/'):]}"
            result = subprocess.run(
                ["git", "cat-file", "blob", git_ref], cwd=repo_dir, capture_output=True, env=_env(repo_dir))
            if result.returncode:
                raise ValueError(f"编译树里取不到 {tag} 的 {file}：{result.stderr.decode('utf-8', 'replace').strip()}")
            (clean / file).parent.mkdir(parents=True, exist_ok=True)
            (clean / file).write_bytes(result.stdout)
        apply(clean, patches)
        for file in files:
            new, old = clean / file, src / file
            if not new.exists():
                if old.exists():
                    old.unlink()
                    changed.append(file)
            elif not old.exists() or old.read_bytes() != new.read_bytes():
                old.parent.mkdir(parents=True, exist_ok=True)
                old.write_bytes(new.read_bytes())
                changed.append(file)
        state_file.write_bytes((clean / STATE).read_bytes())
    return changed


def _env(src: Path) -> dict[str, str]:
    return os.environ | {"GIT_CEILING_DIRECTORIES": str(src.resolve().parent), "LC_ALL": "C"}
