"""A subset of argparse for command-line scripts."""
import sys


class Namespace:
    pass


_missing = object()


class _Argument:
    def __init__(self, names, dest=None, action="store", type=None, default=_missing,
                 choices=None, required=False, nargs=None, const=None, help=None):
        self.names = names
        self.optional = names[0].startswith("-")
        if not self.optional and (len(names) != 1 or dest is not None):
            raise ValueError("expected one positional name")
        if action not in ("store", "store_true", "store_false"):
            raise ValueError("unknown action " + action)
        if nargs not in (None, "?", "+", "*"):
            raise ValueError("unsupported nargs")
        if action != "store" and (nargs is not None or not self.optional):
            raise ValueError("boolean flags take no arguments")
        name = names[0]
        for alias in names:
            if alias.startswith("--"):
                name = alias
                break
        self.dest = dest or (name.lstrip("-").replace("-", "_") if self.optional else name)
        self.action = action
        self.default = default
        if default is _missing:
            self.default = None if action == "store" else action == "store_false"
        self.convert = type
        self.choices = choices
        self.required = required
        self.nargs = nargs
        self.const = const
        self.help = help


class _Group:
    def __init__(self, parser, required):
        self.parser = parser
        self.members = []
        self.required = required

    def add_argument(self, *names, **kwargs):
        arg = self.parser.add_argument(*names, **kwargs)
        self.members.append(arg)
        return arg


class _Commands:
    def __init__(self, dest, required):
        self.dest = dest
        self.required = required
        self.parsers = {}

    def add_parser(self, name, **kwargs):
        if name in self.parsers:
            raise ValueError("duplicate command " + name)
        parser = ArgumentParser(**kwargs)
        self.parsers[name] = parser
        return parser


def _option(token):
    if not token.startswith("-") or token == "-":
        return False
    try:
        float(token)
        return False
    except ValueError:
        return True


class ArgumentParser:
    def __init__(self, prog=None, description=None, add_help=True):
        self.prog = prog or sys.argv[0]
        self.description = description
        self.add_help = add_help
        self.arguments = []
        self.options = {}
        self.positionals = []
        self.groups = []
        self.commands = None

    def add_argument(self, *names, **kwargs):
        arg = _Argument(names, **kwargs)
        if arg.optional:
            for name in names:
                if not name.startswith("-") or name in self.options:
                    raise ValueError("invalid or duplicate option " + name)
            for name in names:
                self.options[name] = arg
        else:
            if self.commands is not None:
                raise ValueError("positional arguments must precede subcommands")
            self.positionals.append(arg)
        self.arguments.append(arg)
        return arg

    def add_mutually_exclusive_group(self, required=False):
        group = _Group(self, required)
        self.groups.append(group)
        return group

    def add_subparsers(self, dest=None, required=False):
        if self.commands is not None:
            raise ValueError("duplicate subparsers")
        self.commands = _Commands(dest, required)
        return self.commands

    def error(self, message):
        sys.stderr.write(self.prog + ": error: " + message + "\n")
        raise SystemExit(2)

    def print_help(self):
        print("usage:", self.prog)
        if self.description:
            print(self.description)
        for arg in self.arguments:
            print("  " + ", ".join(arg.names), arg.help or "")
        if self.commands:
            print("commands:", ", ".join(self.commands.parsers))

    def _value(self, arg, raw):
        try:
            value = arg.convert(raw) if arg.convert is not None else raw
        except (ValueError, TypeError):
            self.error("invalid value for " + arg.names[0])
        if arg.choices is not None and value not in arg.choices:
            self.error("invalid choice for " + arg.names[0])
        return value

    def _store(self, output, arg, values):
        if arg.action != "store":
            if values:
                self.error("unexpected value for " + arg.names[0])
            value = arg.action == "store_true"
        elif not values and arg.nargs not in ("?", "*"):
            self.error("missing value for " + arg.names[0])
        elif arg.nargs in ("+", "*"):
            value = [self._value(arg, raw) for raw in values]
        elif values:
            value = self._value(arg, values[0])
        else:
            value = arg.const if arg.optional else arg.default
            if isinstance(value, str):
                value = self._value(arg, value)
        setattr(output, arg.dest, value)

    def parse_args(self, args=None):
        tokens = sys.argv[1:] if args is None else list(args)
        result = Namespace()
        seen = []
        pending = []
        options = True
        child = None
        index = 0
        while index < len(tokens):
            token = tokens[index]
            index += 1
            if options and token == "--":
                options = False
            elif options and self.add_help and token in ("-h", "--help"):
                self.print_help()
                raise SystemExit(0)
            elif options and _option(token):
                name, separator, attached = token.partition("=")
                if name not in self.options:
                    self.error("unknown option " + name)
                arg = self.options[name]
                values = []
                if separator:
                    values.append(attached)
                elif arg.action == "store":
                    while index < len(tokens) and not _option(tokens[index]):
                        values.append(tokens[index])
                        index += 1
                        if arg.nargs not in ("+", "*"):
                            break
                self._store(result, arg, values)
                seen.append(arg)
            elif self.commands and len(pending) >= len(self.positionals):
                if token not in self.commands.parsers:
                    self.error("unknown command " + token)
                child = token
                break
            else:
                pending.append(token)

        offset = 0
        required = sum(arg.nargs not in ("?", "*") for arg in self.positionals)
        for arg in self.positionals:
            if arg.nargs not in ("?", "*"):
                required -= 1
            size = max(0, len(pending) - offset - required)
            if arg.nargs not in ("+", "*"):
                size = min(size, 1)
            self._store(result, arg, pending[offset:offset + size])
            offset += size
        if offset < len(pending):
            self.error("unexpected argument " + pending[offset])
        for arg in self.arguments:
            if arg.optional and arg not in seen:
                if arg.required:
                    self.error("missing option " + arg.names[0])
                if not hasattr(result, arg.dest):
                    value = arg.default
                    if isinstance(value, str) and arg.convert is not None:
                        value = self._value(arg, value)
                    setattr(result, arg.dest, value)
        for group in self.groups:
            used = sum(arg in seen for arg in group.members)
            if used > 1 or (group.required and used == 0):
                self.error("choose one of " + ", ".join(a.names[0] for a in group.members))
        if self.commands:
            if self.commands.required and child is None:
                self.error("missing command")
            if self.commands.dest:
                setattr(result, self.commands.dest, child)
            if child is not None:
                nested = self.commands.parsers[child].parse_args(tokens[index:])
                for key, value in nested.__dict__.items():
                    setattr(result, key, value)
        return result
