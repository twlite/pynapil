import argparse
import asyncio
from getpass import getpass
from pathlib import Path

from pynapil import dlopen, find_binding


async def main():
    bcrypt = dlopen(find_binding("@node-rs/bcrypt"))
    password = getpass("Password: ")
    hashed = await bcrypt.hash(password, 12, None, None, True)
    print(hashed)
    print("Verified:", await bcrypt.verify(getpass("Verify password: "), hashed))


if __name__ == "__main__":
    asyncio.run(main())
