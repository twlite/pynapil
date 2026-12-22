import argparse
import asyncio
import json
from pathlib import Path

from pynapil import dlopen, find_binding


async def main():
    swc = dlopen(find_binding("@swc/core"))
    options = json.dumps(
        {
            "filename": "example.ts",
            "jsc": {"parser": {"syntax": "typescript"}, "target": "es2020"},
        }
    ).encode()
    result = await swc.transform("let x: number = 5;\nconsole.log(x);", False, options)
    print(result.code)


if __name__ == "__main__":
    asyncio.run(main())
