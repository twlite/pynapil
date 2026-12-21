# Working on Pineapple

Pineapple is a CPython host for the Node-API C ABI. It does not embed Node.js or
a JavaScript engine.

## Repository layout

- `src/pineapple/`: public Python API and the Python value model.
- `native/`: C++ implementation of Node-API and the CPython extension.
- `vendor/node-api/`: upstream Node-API headers, supplied verbatim.
- `vendor/libuv/`: upstream libuv ABI headers only; no libuv implementation.
- `tests/`: native C fixtures, ABI inventory, and real addon integration tests.
- `docs/`: public behavior, compatibility, development, and implementation notes.

## Implementation rules

- Keep the C ABI identical to the upstream declarations. Include the vendored
  headers rather than declaring separate copies of Node-API types or signatures.
- Preserve Python exception identity and reference ownership. Use the `Ref`
  RAII wrapper for owned references; distinguish borrowed and owned references.
- Never dereference an opaque `napi_value` token. Resolve it through the current
  environment and its active scopes.
- Call Python only with the GIL held on the owner thread. Native worker
  execution does not hold the GIL. Route completions and thread-safe callbacks
  through the owner-thread queue.
- Keep native library mappings alive while callbacks or data can refer to them.
- Keep libuv scheduling state in the native loop registry. Never pass an emulated
  loop or handle to a separately linked libuv implementation.
- Run native loop callbacks on the owner thread and release registry locks before
  invoking addon code. Use the shared worker pool for Node-API and libuv requests.
- Do not substitute a fake return value for a feature that cannot be implemented.
  Return a truthful Node-API status and document the limitation.
- Do not add package-specific behavior to the generic loader. Test the actual
  native exports; JavaScript wrappers are separate.
- Do not edit generated binaries or commit build products.
- Keep comments for ownership, threading, ABI contracts, and other behavior
  which is not apparent from the implementation. Avoid comments that repeat code.

## Validation

```sh
python -m pip install .
python -X faulthandler -m unittest discover -s tests -v
```

New ABI behavior must have a test using a compiled C addon where possible.
Run the real package tests when touching function calls, object semantics,
memory, or asynchronous behavior. See `docs/development.md`.

Format C and C++ with clang-format using the repository configuration. Format
Python using Ruff. Keep the compatibility document accurate; the existence
of an exported symbol is not proof that Node's semantics are implemented.
