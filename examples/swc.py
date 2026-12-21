import argparse
import asyncio
import json
from pathlib import Path

from pineapple import dlopen


async def main():
    parser = argparse.ArgumentParser(description="Transpile TypeScript using SWC's native addon")
    parser.add_argument("addon", type=Path)
    parser.add_argument("source", type=Path)
    args = parser.parse_args()

    swc = dlopen(args.addon)
    options = json.dumps(
        {
            "filename": str(args.source),
            "jsc": {"parser": {"syntax": "typescript"}, "target": "es2020"},
        }
    ).encode()
    result = await swc.transform(args.source.read_text(), False, options)
    print(result.code)


if __name__ == "__main__":
    asyncio.run(main())
