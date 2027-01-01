"""Makes a program shorter as long as it still shows the same difference."""
import ast
import copy
import time

BATCH = 24


def shrink(source, is_still_wrong, seconds):
    """`is_still_wrong` gets several programs and returns a truth value for each."""
    end = time.monotonic() + seconds
    normal = ast.unparse(ast.parse(source)) + "\n"
    # Other lines can hide a difference in the traceback.
    if not is_still_wrong([normal])[0]:
        return source
    source = normal
    for find, change in [(pieces, without_statements), (parts, with_simpler_part), (pieces, without_statements)]:
        start = 0
        while time.monotonic() < end:
            tree = ast.parse(source)
            found = find(tree)[start:start + BATCH]
            if not found:
                break
            texts = [change(tree, [item]) for item in found]
            good = [item for item, answer in zip(found, is_still_wrong(texts)) if answer]
            if not good:
                start += BATCH
                continue
            # Most changes do not depend on each other. If all work together, this saves rounds.
            candidates = [change(tree, good[:count]) for count in {len(good), len(good) // 2 or 1, 1}]
            answers = is_still_wrong(candidates)
            source = min((text for text, answer in zip(candidates, answers) if answer), key=len, default=texts[found.index(good[0])])
    return source


def text_of(tree):
    return ast.unparse(ast.fix_missing_locations(tree)) + "\n"


def bodies(tree):
    """All lists of statements, the outer ones first."""
    for node in ast.walk(tree):
        for name in ["body", "orelse", "finalbody"]:
            body = getattr(node, name, None)
            if isinstance(body, list) and body:
                yield body, name == "orelse"


def pieces(tree):
    """The list, the first place and the size of some neighboring statements, large pieces first."""
    found = []
    for index, (body, _) in enumerate(bodies(tree)):
        size = len(body)
        while size >= 1:
            for first in range(0, len(body), size):
                if not isinstance(body[first], ast.Pass):
                    found.append((index, first, size))
            size //= 2
    return sorted(found, key=lambda piece: -piece[2])


def without_statements(tree, chosen):
    changed = copy.deepcopy(tree)
    lists = list(bodies(changed))
    unwanted = set()
    for index, first, size in chosen:
        unwanted.update(id(statement) for statement in lists[index][0][first:first + size])
    for body, can_be_empty in lists:
        body[:] = [statement for statement in body if id(statement) not in unwanted]
        if not body and not can_be_empty:
            body.append(ast.Pass())
    return text_of(changed)


class Replace(ast.NodeTransformer):
    """Gives each simpler expression a number, and puts one of them into the program."""

    def __init__(self, wanted=None):
        self.wanted = wanted
        self.count = 0
        self.is_done = False

    def visit(self, node):
        is_target = isinstance(getattr(node, "ctx", None), (ast.Store, ast.Del))
        if self.is_done or not isinstance(node, ast.expr) or is_target:
            return self.generic_visit(node)
        for choice in choices(node):
            if self.count == self.wanted:
                self.is_done = True
                return choice
            self.count += 1
        return self.generic_visit(node)


def parts(tree):
    count = Replace()
    count.visit(copy.deepcopy(tree))
    return list(range(count.count))


def with_simpler_part(tree, chosen):
    """Only the first one, because the others get new numbers."""
    return text_of(Replace(chosen[0]).visit(copy.deepcopy(tree)))


def choices(node):
    if isinstance(node, ast.Constant):
        return []
    inner = [part for part in ast.iter_child_nodes(node) if isinstance(part, ast.expr)]
    inner = [part for part in inner if not isinstance(part, (ast.Starred, ast.FormattedValue))]
    result = [] if isinstance(node, (ast.Starred, ast.JoinedStr, ast.FormattedValue)) else inner
    for name in ["elts", "args", "values"]:
        items = getattr(node, name, None)
        for index in range(len(items) if isinstance(items, list) and not isinstance(node, ast.Dict) else 0):
            fewer = copy.deepcopy(node)
            del getattr(fewer, name)[index]
            if getattr(fewer, name) or isinstance(node, (ast.List, ast.Tuple, ast.Call)):
                result.append(fewer)
    if not isinstance(node, (ast.Name, ast.Starred, ast.FormattedValue)):
        result.append(ast.Constant(1))
    return result
