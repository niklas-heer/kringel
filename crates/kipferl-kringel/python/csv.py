"""CSV rows and dictionaries with double-quoted fields."""
QUOTE_MINIMAL = 0
QUOTE_ALL = 1
QUOTE_NONNUMERIC = 2
QUOTE_NONE = 3


class Error(Exception):
    pass


def _check(delimiter, quotechar):
    for char in (delimiter, quotechar):
        if not isinstance(char, str) or len(char) != 1 or char in "\r\n":
            raise TypeError("expected a single character other than a newline")


def reader(iterable, *, delimiter=",", quotechar='"', strict=False):
    _check(delimiter, quotechar)
    return _rows(iter(iterable), delimiter, quotechar, strict)


def _rows(lines, delimiter, quotechar, strict):
    row = []
    field = []
    quoted = False
    closed = False
    for line in lines:
        if not isinstance(line, str):
            raise Error("expected text")
        index = 0
        while index < len(line):
            char = line[index]
            index += 1
            if quoted:
                if char != quotechar:
                    field.append(char)
                elif index < len(line) and line[index] == quotechar:
                    field.append(quotechar)
                    index += 1
                else:
                    quoted = False
                    closed = True
            elif char == delimiter:
                row.append("".join(field))
                field = []
                closed = False
            elif char in "\r\n":
                if line[index:].strip("\r\n"):
                    raise Error("newline in unquoted field")
                break
            elif closed and strict:
                raise Error("expected delimiter after quote")
            elif char == quotechar and not field and not closed:
                quoted = True
            else:
                field.append(char)
        if not quoted:
            if field or row or closed:
                row.append("".join(field))
            yield row
            row = []
            field = []
            closed = False
    if quoted:
        if strict:
            raise Error("unexpected end of quoted field")
        row.append("".join(field))
        yield row


class DictReader:
    def __init__(self, f, fieldnames=None, restkey=None, restval=None, **options):
        self.reader = reader(f, **options)
        self._names = fieldnames
        self.restkey = restkey
        self.restval = restval

    @property
    def fieldnames(self):
        if self._names is None:
            self._names = next(self.reader, None)
        return self._names

    def __iter__(self):
        return self

    def __next__(self):
        names = self.fieldnames
        row = next(self.reader)
        while not row:
            row = next(self.reader)
        result = dict(zip(names, row))
        if len(row) > len(names):
            result[self.restkey] = row[len(names):]
        for name in names[len(row):]:
            result[name] = self.restval
        return result


class writer:
    def __init__(self, file, *, delimiter=",", quotechar='"', lineterminator="\r\n",
                 quoting=QUOTE_MINIMAL):
        _check(delimiter, quotechar)
        if quoting not in (QUOTE_MINIMAL, QUOTE_ALL, QUOTE_NONNUMERIC, QUOTE_NONE):
            raise ValueError("invalid quoting")
        self.write = file.write
        self.delimiter = delimiter
        self.quote = quotechar
        self.end = lineterminator
        self.quoting = quoting

    def writerow(self, row):
        fields = []
        for value in row:
            field = "" if value is None else str(value)
            wrap = self.quoting == QUOTE_ALL
            if self.quoting == QUOTE_NONNUMERIC and not isinstance(value, (int, float)):
                wrap = True
            if wrap or any(c in field for c in self.delimiter + self.quote + self.end):
                if self.quoting == QUOTE_NONE:
                    raise Error("field requires escaping")
                field = self.quote + field.replace(self.quote, self.quote * 2) + self.quote
            fields.append(field)
        if fields == [""]:
            if self.quoting == QUOTE_NONE:
                raise Error("single empty field must be quoted")
            fields[0] = self.quote * 2
        return self.write(self.delimiter.join(fields) + self.end)

    def writerows(self, rows):
        for row in rows:
            self.writerow(row)


class DictWriter:
    def __init__(self, f, fieldnames, restval="", extrasaction="raise", **options):
        if extrasaction not in ("raise", "ignore"):
            raise ValueError("invalid extrasaction")
        self.fieldnames = list(fieldnames)
        self.restval = restval
        self.extrasaction = extrasaction
        self.writer = writer(f, **options)

    def writeheader(self):
        return self.writer.writerow(self.fieldnames)

    def writerow(self, rowdict):
        if self.extrasaction == "raise" and any(k not in self.fieldnames for k in rowdict):
            raise ValueError("unknown field")
        return self.writer.writerow(rowdict.get(k, self.restval) for k in self.fieldnames)

    def writerows(self, rows):
        for row in rows:
            self.writerow(row)
