import argparse
import asyncio
from getpass import getpass
from pathlib import Path

from pineapple import dlopen


async def main():
    parser = argparse.ArgumentParser(description="Hash and verify a password with the bcrypt addon")
    parser.add_argument("addon", type=Path)
    args = parser.parse_args()

    bcrypt = dlopen(args.addon)
    password = getpass("Password: ")
    hashed = await bcrypt.hash(password, 12, None, None, True)
    print(hashed)
    print("Verified:", await bcrypt.verify(getpass("Verify password: "), hashed))


if __name__ == "__main__":
    asyncio.run(main())
