# Examples

Install Pynapil, then install the examples' native addon dependencies from a
checkout of the repository:

```sh
python -m pip install pynapil
cd examples
pnpm install
```

Run the following commands from `examples/`. Each script finds its installed
native binding without executing the package's JavaScript wrapper.

Draw a scene and save it as `canvas.png`:

```sh
python canvas.py
```

Hash a file, hash and verify a password, or transpile the built-in TypeScript sample:

```sh
python hash.py ../README.md
python bcrypt.py
python swc.py
```

Read metadata from the canvas image using sharp, or trace it to SVG using Vectorizer:

```sh
python image_metadata.py canvas.png
python vectorizer.py canvas.png canvas.svg
```

Pass `--abort-after 0.1` to Vectorizer to request cancellation after 100 ms.
Queued work can be cancelled, but a trace that has already started may finish.

Open a desktop window with bidirectional Python/JavaScript messages:

```sh
python webview.py
```

WebviewJS requires a graphical desktop and its platform webview dependencies.
Sharp uses the libvips library supplied with its platform package. Addons must
have binaries compatible with the current operating system and architecture.
