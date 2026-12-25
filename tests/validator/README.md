# Tests with a local validator

They sign real transactions, but against a validator of this machine with a real Orca pool
copied from mainnet. Nothing here uses real money, nor can reach another network.

They need the [Solana CLI](https://docs.anza.xyz/cli/install), that includes
`solana-test-validator`, and Python 3:

```bash
# Terminal 1: copies the pool and starts the validator in 127.0.0.1:8899
python3 tests/validator/start.py

# Terminal 2
cargo test -p clmm-lp-execution --test validator -- --ignored
```

- The CI also runs them
- The tests create a new wallet and fund it with the faucet of the validator
- `MAINNET_RPC_URL` changes where the pool is copied from, and `LEDGER` where it is saved
- Start the validator again if it has been running for long: the pool does not get new
  trades, and the test moves its price
