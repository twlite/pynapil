import argparse
import asyncio
from pathlib import Path

from pineapple import AbortController, dlopen


async def main():
    parser = argparse.ArgumentParser(
        description="Vectorize an image using the native Vectorizer addon"
    )
    parser.add_argument("addon", type=Path)
    parser.add_argument("image", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--abort-after", type=float, metavar="SECONDS")
    args = parser.parse_args()

    vectorizer = dlopen(args.addon)
    controller = AbortController()
    controller.signal.throwIfAborted()
    promise = vectorizer.vectorize(
        args.image.read_bytes(), vectorizer.Preset.Poster, controller.signal
    )

    timer = None
    if args.abort_after is not None:
        timer = asyncio.get_running_loop().call_later(args.abort_after, controller.abort)

    try:
        svg = await promise
    except RuntimeError as error:
        if getattr(error, "name", None) != "AbortError":
            raise
        print("Vectorization cancelled")
        return
    finally:
        if timer is not None:
            timer.cancel()

    args.output.write_text(vectorizer.optimizeSync(svg), encoding="utf-8")


if __name__ == "__main__":
    asyncio.run(main())
