"""读写 Chromium 的 .pak 资源包（第 5 版）。

格式见 Chromium 的 tools/grit/grit/format/data_pack.py：
  uint32 版本、uint8 编码、3 字节填充、uint16 资源数、uint16 别名数，
  然后是 资源数+1 个 (uint16 编号, uint32 偏移)，最后一个是结束位置；
  再是 别名数 个 (uint16 编号, uint16 资源序号)，最后是数据。
"""

import struct
from dataclasses import dataclass, field

HEADER = struct.Struct("<IB3xHH")
ENTRY = struct.Struct("<HI")
ALIAS = struct.Struct("<HH")


@dataclass
class Pak:
    encoding: int
    resources: dict[int, bytes]
    aliases: list[tuple[int, int]] = field(default_factory=list)

    @classmethod
    def parse(cls, data: bytes) -> "Pak":
        if len(data) < HEADER.size:
            raise ValueError("不是 .pak 文件：太短")
        version, encoding, count, alias_count = HEADER.unpack_from(data)
        if version != 5:
            raise ValueError(f"只支持第 5 版 .pak，这个是第 {version} 版")
        start = HEADER.size
        entries = [ENTRY.unpack_from(data, start + ENTRY.size * i) for i in range(count + 1)]
        start += ENTRY.size * (count + 1)
        aliases = [ALIAS.unpack_from(data, start + ALIAS.size * i) for i in range(alias_count)]
        if entries[-1][1] != len(data):
            raise ValueError(".pak 的结束位置与文件长度不符")
        resources = {}
        for (number, begin), (_, end) in zip(entries, entries[1:]):
            if not begin <= end <= len(data):
                raise ValueError(f".pak 里资源 {number} 的位置不对")
            resources[number] = data[begin:end]
        return cls(encoding, resources, aliases)

    def serialize(self) -> bytes:
        numbers = sorted(self.resources)
        if any(index >= len(numbers) for _, index in self.aliases):
            raise ValueError(".pak 的别名指向不存在的资源")
        offset = HEADER.size + ENTRY.size * (len(numbers) + 1) + ALIAS.size * len(self.aliases)
        head = [HEADER.pack(5, self.encoding, len(numbers), len(self.aliases))]
        for number in numbers:
            head.append(ENTRY.pack(number, offset))
            offset += len(self.resources[number])
        head.append(ENTRY.pack(0, offset))
        head += [ALIAS.pack(number, index) for number, index in self.aliases]
        return b"".join(head) + b"".join(self.resources[number] for number in numbers)
