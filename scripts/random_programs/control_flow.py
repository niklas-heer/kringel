"""Small programs that continue after errors and close suspended work explicitly.

Each printed line is one event. Use only values with stable representations, so the
comparison can check the whole transcript, including traceback lines, verbatim.
"""

COMMON = '''\
def details(error):
    if error is None:
        return None
    lines = []
    trace = error.__traceback__
    for _ in range(12):
        if trace is None:
            break
        lines.append(trace.tb_lineno)
        trace = trace.tb_next
    return type(error).__name__, error.args, lines

def caught(where, error):
    print(where, details(error), 'cause', details(error.__cause__),
          'context', details(error.__context__), error.__suppress_context__)

def attempt(name, function, *args):
    print('call', name, args)
    try:
        value = function(*args)
    except Exception as error:
        caught('caught', error)
    else:
        print('result', name, value)

def guard(x, y):
    print('guard', x, y)
    if x == y:
        try:
            raise ValueError('equal', x)
        except ValueError as first:
            raise TypeError('guard', y) from first
    return x < y

def choose(pair):
    match pair:
        case (x, y) if guard(x, y):
            return x + y
        case _:
            return pair

class Manager:
    def __init__(self, mode):
        self.mode = mode

    def __enter__(self):
        print('enter', self.mode)
        return self.mode

    def __exit__(self, kind, error, trace):
        print('exit', self.mode, trace is not None)
        if error is not None:
            caught('exiting', error)
            if self.mode == 'replace':
                raise RuntimeError('exit') from None
        return self.mode == 'suppress'
'''

GENERATOR = '''
def child(mode, pair, repeat):
    with Manager(mode):
        try:
            raise ValueError('child', pair)
        except ValueError as original:
            caught('suspended', original)
            try:
                sent = yield ('ready', pair)
                print('received', sent)
                if repeat:
                    raise
                yield choose(pair)
            except LookupError as injected:
                caught('injected', injected)
            finally:
                print('finally', pair)
    return pair
'''

DELEGATION = '''
def middle(*args):
    return (yield from child(*args))

def parent(*args):
    try:
        pair = yield from middle(*args)
        print('delegated', pair)
        yield choose(pair)
        return pair
    finally:
        print('parent finally')
'''

ITERATOR = '''
def delegate(pair):
    try:
        result = yield from pair
        print('exhausted', result)
    except LookupError as error:
        caught('injected', error)
    finally:
        print('delegate finally')
'''

COROUTINE = '''
class Pause:
    def __init__(self, value):
        self.value = value

    def __await__(self):
        try:
            first = yield self.value
            second = yield None
            return first, second
        finally:
            print('pause finally', self.value)

class AsyncManager(Manager):
    async def __aenter__(self):
        print('entered', await Pause('entry'))
        return self.__enter__()

    async def __aexit__(self, kind, error, trace):
        if kind is not GeneratorExit:
            print('leaving', await Pause('exit'))
        return self.__exit__(kind, error, trace)

async def inner(pair):
    try:
        raise ValueError('inner', pair)
    except ValueError as error:
        caught('suspended', error)
        print('received', await Pause('body'))
        return choose(pair)

async def outer(mode, pair):
    try:
        async with AsyncManager(mode):
            return await inner(pair)
        return 'suppressed'
    finally:
        print('outer finally')
'''


FORWARDING = '''
def observe(source):
    try:
        raise KeyError('parent')
    except KeyError:
        try:
            print('returned', (yield from source))
        except BaseException as error:
            caught('parent received', error)
            raise

def receive():
    try:
        yield 'open'
    except BaseException as error:
        caught('child received', error)
        raise
'''

CUSTOM = '''
class Unexpected(Exception):
    def __init__(self):
        raise RuntimeError('constructed too early')

class Custom:
    def __iter__(self):
        return self

    def __next__(self):
        return 'custom'

    def throw(self, kind):
        print('forwarded class', kind is Unexpected)
        return 'handled'

    @property
    def send(self):
        raise StopIteration(23)
'''


def forwarding(random):
    """Change the receiver and its state independently of the delegator."""
    variant = random.choice(['throw', 'close', 'closed', 'custom'])
    source = [FORWARDING]
    if variant == 'custom':
        source.append(CUSTOM)
        source.append("child_it = Custom()\n")
    else:
        source.append("child_it = receive()\n")
    source.append("parent_it = observe(child_it)\nattempt('prime', parent_it.__next__)\n")
    if variant == 'custom':
        source.append("attempt('custom', lambda: parent_it.throw(Unexpected))\n")
        source.append("attempt('descriptor', parent_it.send, 1)\n")
    elif variant == 'closed':
        source.append("attempt('close child', child_it.close)\n")
        source.append(f"attempt('complete', parent_it.throw, StopIteration({random.randint(1, 99)}))\n")
    elif variant == 'throw':
        source.append("attempt('propagate', parent_it.throw, ValueError('injected'))\n")
    source.append("attempt('close parent', parent_it.close)\n")
    return ''.join(source)


def create(random):
    """Interleave a bounded series of resumptions with ordinary calls and catches."""
    source = [COMMON]
    kind = random.choice(['child', 'parent', 'delegate', 'outer'])
    if kind in ('child', 'parent'):
        source.append(GENERATOR)
    if kind == 'parent':
        source.append(DELEGATION)
    if kind == 'delegate':
        source.append(ITERATOR)
    if kind == 'outer':
        source.append(COROUTINE)

    def pair():
        return random.randint(-2, 2), random.randint(-2, 2)

    mode = random.choice(['propagate', 'replace', 'suppress'])
    values = pair()
    if kind == 'delegate':
        call = f'delegate({values})'
    elif kind == 'outer':
        call = f'outer({mode!r}, {values})'
    else:
        call = f'{kind}({mode!r}, {values}, {random.choice([True, False])})'
    source.append(f"\nwork = {call}\n")
    if random.randrange(4) == 0:
        source.append("attempt('unstarted', work.send, 1)\n")
    source.append("attempt('start', work.send, None)\n")
    # Two yields each for async entry, the body and exit. Leave room to retry
    # after completion or to close at any earlier suspension.
    steps = 7 if kind == 'outer' else 4
    for _ in range(random.randint(1, steps)):
        if random.choice([True, False]):
            source.append(f"attempt('choose', choose, {pair()})\n")
        action = random.randrange(6)
        if action == 0:
            source.append(f"attempt('throw', work.throw, LookupError({random.randint(1, 9)}))\n")
        elif action == 1 and kind != 'outer':
            source.append("attempt('next', work.__next__)\n")
        else:
            value = random.choice([None, 0, pair()])
            source.append(f"attempt('send', work.send, {value})\n")
    source.append("attempt('close', work.close)\n")
    if random.choice([True, False]):
        source.append("attempt('again', work.send, None)\n")
    # Follow a caught failure with more work. Sometimes let an exception
    # reach the runner as well.
    x, y = pair()
    if random.randrange(3) == 0:
        source.append(forwarding(random))
    source.append(f"attempt('caught guard', choose, {(x, x)})\n")
    source.append(f"print('done', choose({(x, y)}))\n")
    return ''.join(source)
