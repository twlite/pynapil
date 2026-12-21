# Contributing

Before opening a pull request, run the native fixtures and the ABI inventory
test as described in [development](docs/development.md).

Compatibility fixes should include a native reproduction where possible.
Keep the public Python API and Node-API signatures stable, and document
behavior that differs from Node.js. A passing symbol inventory alone is not a
compatibility test.

For implementation details, read [architecture](docs/architecture.md) and
[AGENTS.md](AGENTS.md).
