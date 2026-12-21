# Examples

Install Pineapple and download the pinned Linux x86-64 GNU native binaries:

```sh
python -m pip install .
bash scripts/download-test-addons.sh /tmp/pineapple-addons
```

The examples call the native exports directly. They do not load the JavaScript
wrapper shipped with each npm package.

```sh
ADDONS=/tmp/pineapple-addons
python examples/canvas.py "$ADDONS/canvas/package/skia.linux-x64-gnu.node"
python examples/hash.py "$ADDONS/xxhash/package/xxhash.linux-x64-gnu.node" README.md
python examples/bcrypt.py "$ADDONS/bcrypt/package/bcrypt.linux-x64-gnu.node"
```

Transpile a TypeScript file:

```sh
printf 'const answer: number = 42;\n' > /tmp/example.ts
python examples/swc.py "$ADDONS/swc/package/swc.linux-x64-gnu.node" /tmp/example.ts
```

Watch a directory. Press Ctrl+C to unsubscribe:

```sh
python examples/watch.py "$ADDONS/watcher/package/watcher.node" .
```

Poll a pseudoterminal using SerialPort. No physical hardware is needed:

```sh
python examples/serial_poll.py "$ADDONS/serialport/package/prebuilds/linux-x64/@serialport+bindings-cpp.glibc.node"
```

Read metadata from the PNG produced by the canvas example. Sharp requires its
own libvips shared library, supplied by the download script:

```sh
LD_LIBRARY_PATH="$ADDONS/vips/package/lib" \
  python examples/image_metadata.py "$ADDONS/sharp/package/lib/sharp-linux-x64-0.35.6.node" canvas.png
```

Trace an image into an SVG with Vectorizer, then optimize the SVG:

```sh
python examples/vectorizer.py "$ADDONS/vectorizer/package/vectorizer.linux-x64-gnu.node" canvas.png canvas.svg
```

Pass `--abort-after 0.1` to request cancellation after 100 ms. The published
addon can cancel queued work, but a trace that has already started may finish.
