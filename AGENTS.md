# Working on Pynapil

Pynapil is a CPython host for the Node-API C ABI. It does not embed Node.js or
a JavaScript engine.

## Repository layout

- `python/pynapil/`: public Python API and the Python value model.
- `src/runtime.rs`: environments, handles, Python reference ownership, and extension entry points.
- `src/napi/`: Node-API implementation.
- `src/uv/`: native loop implementation and platform functions.
- `src/loader.rs` and `src/loader_windows.rs`: native addon loading.
- `build.rs`: generates Rust ABI layouts from vendored headers.
- `vendor/node-api/`: upstream Node-API headers, supplied verbatim.
- `vendor/libuv/`: upstream libuv ABI headers only; no libuv implementation.
- `tests/`: native C fixtures, ABI inventory, and real addon integration tests.
- `docs/`: public behavior, compatibility, development, and implementation notes.

## Implementation rules

- Keep the C ABI identical to the upstream declarations. Generate ABI layouts from the vendored
  headers rather than maintaining separate declarations.
- Preserve Python exception identity and reference ownership. Use the `Ref`
  RAII wrapper for owned references; distinguish borrowed and owned references.
- Never dereference an opaque `napi_value` token. Resolve it through the current
  environment and its active scopes.
- Call Python only with the GIL held on the owner thread. Native worker
  execution does not hold the GIL. Route completions and thread-safe callbacks
  through the owner-thread queue. Worker state must carry opaque addresses or
  synchronized data, never borrowed Python references.
- The Windows loader may redirect imports in an addon, but must never alter
  the process executable or unrelated loaded modules.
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

## Code style

- Separate functions, methods, types, implementation blocks, and macro invocations
  with a blank line. Separate logical stages inside longer functions where it helps
  readability. Do not insert blank lines mechanically between every statement.
- Document non-obvious interfaces and invariants with Rustdoc. Explain ownership,
  lifetimes, threading, and ABI requirements rather than restating signatures.
- Include a `# Safety` section for unsafe interfaces when callers must uphold
  invariants. For exported ABI functions, follow the upstream contract and document
  host-specific requirements where they differ.
- Keep Python docstrings and C fixture comments focused on behavior and contracts.
- Run formatters, then review spacing manually; rustfmt does not insert all
  useful blank lines.

## Validation

```sh
python -m pip install .
python -X faulthandler -m unittest discover -s tests -v
```

New ABI behavior must have a test using a compiled C addon where possible.
Run the real package tests when touching function calls, object semantics,
memory, or asynchronous behavior. See `docs/development.md`.

Format Rust with rustfmt and Python with Ruff. Keep the native C fixtures formatted consistently. Keep the compatibility document accurate; the existence
of an exported symbol is not proof that Node's semantics are implemented.
