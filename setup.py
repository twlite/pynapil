import sys
from pathlib import Path

from setuptools import Extension, setup

root = Path(__file__).parent
if sys.platform not in ("linux", "darwin"):
    raise RuntimeError("Pineapple currently supports Linux and macOS")

setup(
    ext_modules=[
        Extension(
            "pineapple._native",
            sources=sorted(str(p.relative_to(root)) for p in (root / "native").glob("*.cpp")),
            include_dirs=["vendor/node-api", "vendor/libuv/include", "native"],
            define_macros=[("NAPI_VERSION", "10")],
            extra_compile_args=[
                "-std=c++17",
                "-fvisibility=hidden",
                "-pthread",
                "-Wall",
                "-Wextra",
                "-Wno-missing-field-initializers",
            ],
            extra_link_args=["-pthread"] + (["-ldl"] if sys.platform == "linux" else []),
            language="c++",
        )
    ]
)
