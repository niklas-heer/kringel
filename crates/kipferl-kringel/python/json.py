"""Read and write JSON text for command-line scripts."""


class JSONDecodeError(ValueError):
    def __init__(self, msg, doc, pos):
        self.msg = msg
        self.doc = doc
        self.pos = pos
        self.lineno = doc.count("\n", 0, pos) + 1
        self.colno = pos - doc.rfind("\n", 0, pos)
        super().__init__(f"{msg}: line {self.lineno} column {self.colno} (char {pos})")


_escapes = {'"': '"', "\\": "\\", "b": "\b", "f": "\f", "n": "\n", "r": "\r", "t": "\t"}
_quoted = {value: "\\" + key for key, value in _escapes.items()}
_escapes["/"] = "/"
_digits = "0123456789"
_hex = _digits + "abcdefABCDEF"


class _Reader:
    def __init__(self, text):
        self.text = text
        self.pos = 0

    def error(self, msg):
        raise JSONDecodeError(msg, self.text, self.pos)

    def skip(self):
        while self.pos < len(self.text) and self.text[self.pos] in " \r\n\t":
            self.pos += 1

    def take(self, token):
        if self.text.startswith(token, self.pos):
            self.pos += len(token)
            return True
        return False

    def codepoint(self):
        digits = self.text[self.pos:self.pos + 4]
        if len(digits) != 4 or any(c not in _hex for c in digits):
            self.error("Invalid Unicode escape")
        self.pos += 4
        return int(digits, 16)

    def string(self):
        if not self.take('"'):
            self.error("Expecting string")
        result = []
        while self.pos < len(self.text):
            char = self.text[self.pos]
            self.pos += 1
            if char == '"':
                return "".join(result)
            if char == "\\":
                if self.take("u"):
                    point = self.codepoint()
                    if 0xd800 <= point <= 0xdbff and self.take("\\u"):
                        low = self.codepoint()
                        if not 0xdc00 <= low <= 0xdfff:
                            self.error("Invalid surrogate pair")
                        point = 0x10000 + (point - 0xd800) * 1024 + low - 0xdc00
                    if 0xd800 <= point <= 0xdfff:
                        self.error("Unpaired surrogate")
                    char = chr(point)
                else:
                    if self.pos >= len(self.text) or self.text[self.pos] not in _escapes:
                        self.error("Invalid escape")
                    char = _escapes[self.text[self.pos]]
                    self.pos += 1
            elif ord(char) < 32:
                self.error("Invalid control character")
            result.append(char)
        self.error("Unterminated string")

    def digits(self):
        start = self.pos
        while self.pos < len(self.text) and self.text[self.pos] in _digits:
            self.pos += 1
        if start == self.pos:
            self.error("Expecting digit")

    def number(self):
        start = self.pos
        self.take("-")
        if not self.take("0"):
            self.digits()
        floating = self.take(".")
        if floating:
            self.digits()
        if self.take("e") or self.take("E"):
            floating = True
            if not self.take("+"):
                self.take("-")
            self.digits()
        raw = self.text[start:self.pos]
        return float(raw) if floating else int(raw)

    def value(self):
        self.skip()
        if self.pos >= len(self.text):
            self.error("Expecting value")
        if self.text[self.pos] == '"':
            return self.string()
        if self.take("null"):
            return None
        if self.take("true"):
            return True
        if self.take("false"):
            return False
        for word in ("NaN", "Infinity", "-Infinity"):
            if self.take(word):
                return float(word)
        mapping = self.take("{")
        if not mapping and not self.take("["):
            return self.number()
        end = "}" if mapping else "]"
        result = {} if mapping else []
        self.skip()
        if self.take(end):
            return result
        while True:
            if mapping:
                self.skip()
                key = self.string()
                self.skip()
                if not self.take(":"):
                    self.error("Expecting colon")
                result[key] = self.value()
            else:
                result.append(self.value())
            self.skip()
            if self.take(end):
                return result
            if not self.take(","):
                self.error("Expecting comma")


def loads(s):
    if not isinstance(s, str):
        raise TypeError("expected JSON text")
    reader = _Reader(s)
    result = reader.value()
    reader.skip()
    if reader.pos != len(s):
        reader.error("Extra data")
    return result


def load(fp):
    return loads(fp.read())


def _escape(point):
    return "\\u" + hex(point)[2:].rjust(4, "0")


def _quote(text, ascii_only):
    parts = ['"']
    for char in text:
        point = ord(char)
        if char in _quoted:
            parts.append(_quoted[char])
        elif point < 32 or (ascii_only and point > 126):
            if point > 0xffff:
                offset = point - 0x10000
                parts.append(_escape(0xd800 + offset // 1024))
                point = 0xdc00 + offset % 1024
            parts.append(_escape(point))
        else:
            parts.append(char)
    parts.append('"')
    return "".join(parts)


def dumps(obj, *, ensure_ascii=True, indent=None, separators=None, sort_keys=False,
          allow_nan=True):
    if separators is None:
        separators = (", " if indent is None else ",", ": ")
    comma, colon = separators
    unit = indent if isinstance(indent, str) else " " * (indent or 0)
    active = []

    def encode(item, depth):
        if item is None:
            return "null"
        if item is True:
            return "true"
        if item is False:
            return "false"
        if isinstance(item, str):
            return _quote(item, ensure_ascii)
        if isinstance(item, (int, float)):
            number = str(item)
            special = {"nan": "NaN", "inf": "Infinity", "-inf": "-Infinity"}
            if number in special:
                if not allow_nan:
                    raise ValueError("Non-finite number")
                return special[number]
            return number
        if not isinstance(item, (list, tuple, dict)):
            raise TypeError("Object is not JSON serializable")
        if any(parent is item for parent in active):
            raise ValueError("Circular reference detected")
        active.append(item)
        parts = []
        if isinstance(item, dict):
            left, right = "{", "}"
            for key in sorted(item) if sort_keys else item:
                if isinstance(key, str):
                    name = key
                elif key is None or isinstance(key, (int, float)):
                    name = encode(key, depth + 1)
                else:
                    raise TypeError("Invalid JSON object key")
                parts.append(_quote(name, ensure_ascii) + colon + encode(item[key], depth + 1))
        else:
            left, right = "[", "]"
            for value in item:
                parts.append(encode(value, depth + 1))
        active.pop()
        if not parts or indent is None:
            return left + comma.join(parts) + right
        pad = "\n" + unit * depth
        line = pad + unit
        return left + line + (comma + line).join(parts) + pad + right

    return encode(obj, 0)


def dump(obj, fp, **kwargs):
    fp.write(dumps(obj, **kwargs))
