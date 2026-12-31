"""Run 25 small Python feature checks on one engine and compare with CPython.

Usage: python3.12 evidence/features.py COMMAND [COMPILE_COMMAND]

COMMAND receives the program's path. An engine that only runs compiled files
needs a compile command too, such as './kringel compile {source} {output}'.
The Python running this script is the reference.
"""
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

FEATURES = {
    'generator expression': (
        'print(sum(x*x for x in range(4)))\n'
    ),
    'non-literal default': (
        'D=[1]\n'
        'def f(a=D):\n'
        '    return a\n'
        'print(f() is D)\n'
    ),
    'keyword-only argument': (
        'def f(a,*,b=2):\n'
        '    return a+b\n'
        'print(f(1,b=3))\n'
    ),
    'positional-only argument': (
        'def f(a,/,b):\n'
        '    return a+b\n'
        'print(f(1,2))\n'
    ),
    'implicit line continuation': (
        'x=(1\n'
        '+2)\n'
        'print(x)\n'
    ),
    'raise from': (
        'try:\n'
        "    raise ValueError('a') from None\n"
        'except ValueError:\n'
        "    print('ok')\n"
    ),
    'assignment expression': (
        'if (n:=3)>2:\n'
        '    print(n)\n'
    ),
    'async def compiles': (
        'async def f():\n'
        '    return 1\n'
        "print('ok')\n"
    ),
    'starred unpacking': (
        'a,*b=[1,2,3]\n'
        'print(b)\n'
    ),
    'dict unpacking in display': (
        "print({**{'a':1},'b':2})\n"
    ),
    'lambda default': (
        'x=5\n'
        'f=lambda a=x: a\n'
        'print(f())\n'
    ),
    'metaclass keyword': (
        'class M(type):\n'
        '    pass\n'
        'class A(metaclass=M):\n'
        '    pass\n'
        'print(type(A) is M)\n'
    ),
    'big integers': (
        'print(2**100)\n'
    ),
    'multiple inheritance': (
        'class A:\n'
        '    def a(self): return 1\n'
        'class B:\n'
        '    def b(self): return 2\n'
        'class C(A,B):\n'
        '    pass\n'
        'print(C().b())\n'
    ),
    'descriptor __get__': (
        'class D:\n'
        '    def __get__(self,o,t): return 7\n'
        'class A:\n'
        '    x=D()\n'
        'print(A().x)\n'
    ),
    '__getattr__ hook': (
        'class A:\n'
        '    def __getattr__(self,n): return n\n'
        'print(A().zz)\n'
    ),
    'three-argument type()': (
        "T=type('T',(object,),{'v':1})\n"
        'print(T.v)\n'
    ),
    '__init_subclass__': (
        'class A:\n'
        "    def __init_subclass__(cls): print('sub')\n"
        'class B(A):\n'
        '    pass\n'
    ),
    'generator send': (
        'def g():\n'
        '    x=yield 1\n'
        '    print(x)\n'
        '    yield 2\n'
        'i=g()\n'
        'next(i)\n'
        'i.send(5)\n'
    ),
    'subclass dict': (
        'class D(dict):\n'
        '    pass\n'
        'd=D()\n'
        "d['a']=1\n"
        "print(d['a'])\n"
    ),
    '__set_name__': (
        'class D:\n'
        '    def __set_name__(self,o,n): print(n)\n'
        'class A:\n'
        '    x=D()\n'
    ),
    'import threading': (
        'import threading\n'
        "print('ok')\n"
    ),
    'finally in generator': (
        'def g():\n'
        '    try:\n'
        '        yield 1\n'
        '    finally:\n'
        "        print('fin')\n"
        'for x in g():\n'
        '    pass\n'
    ),
    '__slots__': (
        'class A:\n'
        "    __slots__=('x',)\n"
        'a=A()\n'
        'a.x=1\n'
        'print(a.x)\n'
    ),
    'exception __context__': (
        'try:\n'
        '    try:\n'
        '        1/0\n'
        '    except ZeroDivisionError as e:\n'
        "        raise ValueError('x')\n"
        'except ValueError as e:\n'
        '    print(type(e.__context__).__name__)\n'
    ),
}


def run(command, path):
    result = subprocess.run([*command, str(path)], capture_output=True, text=True, timeout=10)
    return result.returncode, result.stdout, result.stderr


def run_engine(engine, compiler, source):
    if not compiler:
        return run(engine, source)
    output = source.with_suffix(".compiled")
    command = [part.format(source=source, output=output) for part in compiler]
    result = subprocess.run(command, capture_output=True, text=True, timeout=10)
    if result.returncode != 0:
        return result.returncode, "", result.stderr
    return run(engine, output)


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    engine = shlex.split(sys.argv[1])
    compiler = shlex.split(sys.argv[2]) if len(sys.argv) == 3 else []
    passed = 0
    with tempfile.TemporaryDirectory() as folder:
        for number, (name, source) in enumerate(FEATURES.items()):
            path = Path(folder) / f"feature_{number}.py"
            path.write_text(source)
            code, expected, error = run([sys.executable], path)
            if code != 0:
                sys.exit(f"reference failed on {name}: {error}")
            code, actual, error = run_engine(engine, compiler, path)
            ok = code == 0 and actual == expected
            passed += ok
            detail = "" if ok else ((error or actual).strip().splitlines() or ["no output"])[-1][:90]
            print(f"{'pass' if ok else 'FAIL'}  {name:28} {detail}".rstrip())
    print(f"{passed} of {len(FEATURES)}")


main()
