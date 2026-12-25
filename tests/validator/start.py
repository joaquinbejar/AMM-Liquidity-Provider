#!/usr/bin/env python3
"""Starts a local validator with a real Orca pool copied from mainnet.

Nothing here uses real money. See README.md
"""

import base64
import json
import os
import subprocess
import sys
import tempfile

MAINNET = os.environ.get("MAINNET_RPC_URL", "https://api.mainnet-beta.solana.com")
PROGRAM = "whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc"
# SOL/USDC, 0.04%
POOL = os.environ.get("POOL", "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE")
NATIVE_MINT = "So11111111111111111111111111111111111111112"
TICKS_PER_ARRAY = 88
# Arrays copied to each side of the price
ARRAYS = 12

ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def base58(data: bytes) -> str:
    number, text = int.from_bytes(data, "big"), ""
    while number:
        number, digit = divmod(number, 58)
        text = ALPHABET[digit] + text
    return "1" * (len(data) - len(data.lstrip(b"\0"))) + text


def solana(*args: str) -> str:
    return subprocess.run(["solana", *args], check=True, capture_output=True, text=True).stdout


def derived_address(*seeds: str) -> str:
    return solana("find-program-derived-address", PROGRAM, *seeds).split()[0]


def main() -> None:
    account = json.loads(solana("account", "--url", MAINNET, "--output", "json", POOL))
    data = base64.b64decode(account["account"]["data"][0])
    key = lambda offset: base58(data[offset : offset + 32])
    spacing = int.from_bytes(data[41:43], "little")
    tick = int.from_bytes(data[81:85], "little", signed=True)

    required = [POOL, key(8), key(133), key(213)]
    # The tokens of the pool, and the ones of its rewards. Those that it does not have are zeros
    mints = {key(101), key(181), key(269), key(397), key(525)}
    required += sorted(mints - {NATIVE_MINT, base58(bytes(32))})
    size = spacing * TICKS_PER_ARRAY
    start = tick // size * size
    optional = [derived_address("string:oracle", f"pubkey:{POOL}")]
    optional += [
        derived_address("string:tick_array", f"pubkey:{POOL}", f"string:{start + i * size}")
        for i in range(-ARRAYS, ARRAYS + 1)
    ]

    ledger = os.environ.get("LEDGER") or os.path.join(tempfile.mkdtemp(), "ledger")
    command = ["solana-test-validator", "--quiet", "--reset", "--ledger", ledger, "--url", MAINNET]
    command += ["--clone-upgradeable-program", PROGRAM]
    for address in required:
        command += ["--clone", address]
    for address in optional:
        command += ["--maybe-clone", address]
    print(f"Pool {POOL}, tick {tick}, ledger {ledger}", flush=True)
    os.execvp(command[0], command)


if __name__ == "__main__":
    sys.exit(main())
