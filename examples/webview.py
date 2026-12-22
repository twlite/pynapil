import json
import logging
import os
import platform
import time

from pynapil import dlopen, find_binding, poll

logger = logging.getLogger(__name__)

binding = find_binding("@webviewjs/webview")
print(f"Loading {binding}")

mod = dlopen(binding)
app = mod.Application()

window = app.createBrowserWindow(
    {
        "title": "Pynapil Desktop",
        "width": 1000,
        "height": 760,
        "visible": True,
        "resizable": True,
        "logical": True,
    }
)

webview = window.createWebview()

started = time.monotonic()
last_update = 0.0
message_count = 0


def send_to_page(data):
    """Send a JSON message from Python to the webview."""
    payload = json.dumps(data)
    webview.evaluateScript(f"window.receiveFromPython({payload})")


def on_ipc_message(message):
    """Handle messages sent by the webview's JavaScript."""
    global message_count

    try:
        data = json.loads(bytes(message.body).decode("utf-8"))
        message_count += 1

        print(f"[Webview -> Python] {data}")

        action = data.get("action")

        if action == "greet":
            name = str(data.get("name", "World")).strip() or "World"
            reply = {
                "type": "greeting",
                "message": f"Hello, {name}! This came from Python {platform.python_version()}.",
                "count": message_count,
            }

        elif action == "calculate":
            a = float(data["a"])
            b = float(data["b"])

            reply = {
                "type": "calculation",
                "message": f"{a:g} + {b:g} = {a + b:g}",
                "result": a + b,
                "count": message_count,
            }

        elif action == "system":
            reply = {
                "type": "system",
                "message": f"Running on {platform.system()} ({platform.machine()})",
                "count": message_count,
            }

        else:
            reply = {
                "type": "error",
                "message": f"Unknown action: {action}",
            }

        send_to_page(reply)

    except Exception as exc:
        logger.exception("IPC error")
        send_to_page(
            {
                "type": "error",
                "message": str(exc),
            }
        )


# Register the native callback before loading the page.
webview.onIpcMessage(on_ipc_message)

webview.loadHtml("""
<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <style>
        * { box-sizing: border-box; }

        body {
            margin: 0;
            padding: 40px;
            background: #101114;
            color: #eeeeee;
            font-family: -apple-system, BlinkMacSystemFont, sans-serif;
        }

        h1 {
            font-size: 34px;
            letter-spacing: -1px;
            margin: 0 0 8px;
        }

        p { color: #999ca5; }

        .grid {
            display: grid;
            grid-template-columns: repeat(3, 1fr);
            gap: 12px;
            margin: 28px 0;
        }

        .card, .panel {
            background: #191b20;
            border: 1px solid #2c2f36;
            border-radius: 12px;
            padding: 20px;
        }

        .label {
            font-size: 12px;
            color: #999ca5;
            margin-bottom: 10px;
        }

        .value {
            font-size: 23px;
            overflow-wrap: anywhere;
        }

        h2 {
            margin: 0 0 8px;
            font-size: 19px;
        }

        .controls {
            display: flex;
            gap: 10px;
            margin: 20px 0;
            flex-wrap: wrap;
        }

        input {
            flex: 1;
            min-width: 120px;
            padding: 11px;
            background: #101114;
            border: 1px solid #383c45;
            border-radius: 7px;
            color: white;
            font: inherit;
        }

        button {
            padding: 11px 17px;
            border: 0;
            border-radius: 7px;
            background: #eee;
            color: #111;
            font: inherit;
            cursor: pointer;
        }

        button:hover { background: #c8c8c8; }

        .log {
            height: 190px;
            overflow-y: auto;
            padding: 14px;
            background: #101114;
            border: 1px solid #2c2f36;
            border-radius: 8px;
            font: 13px/1.8 monospace;
            overflow-wrap: anywhere;
        }

        .from-js { color: #7db6ff; }
        .from-python { color: #79d9a2; }

        footer {
            margin-top: 24px;
            font-size: 12px;
            color: #686d79;
        }
    </style>
</head>
<body>
    <h1>Python Desktop</h1>
    <p>CPython + Pynapil + WebviewJS</p>

    <div class="grid">
        <div class="card">
            <div class="label">Python version</div>
            <div class="value" id="python">...</div>
        </div>
        <div class="card">
            <div class="label">Operating system</div>
            <div class="value" id="os">...</div>
        </div>
        <div class="card">
            <div class="label">Architecture</div>
            <div class="value" id="arch">...</div>
        </div>
        <div class="card">
            <div class="label">CPU cores</div>
            <div class="value" id="cpu">...</div>
        </div>
        <div class="card">
            <div class="label">Process ID</div>
            <div class="value" id="pid">...</div>
        </div>
        <div class="card">
            <div class="label">Uptime</div>
            <div class="value" id="uptime">0s</div>
        </div>
    </div>

    <div class="panel">
        <h2>Bidirectional IPC</h2>
        <p>Send messages to Python through the native Node-API addon.</p>

        <div class="controls">
            <input id="name" value="World" placeholder="Your name">
            <button onclick="greet()">Greet</button>
            <button onclick="systemInfo()">System info</button>
        </div>

        <div class="controls">
            <input id="a" type="number" value="20">
            <input id="b" type="number" value="22">
            <button onclick="calculate()">Calculate in Python</button>
        </div>

        <div class="log" id="log"></div>
    </div>

    <footer>
        Native Node-API addon hosted directly by CPython.
        No Node.js process required.
    </footer>

    <script>
        const log = document.getElementById("log");

        function appendLog(source, message) {
            const entry = document.createElement("div");
            entry.className = source === "Python"
                ? "from-python"
                : "from-js";
            entry.textContent = `[${source}] ${message}`;
            log.appendChild(entry);
            log.scrollTop = log.scrollHeight;
        }

        function send(data) {
            appendLog("JavaScript", JSON.stringify(data));
            window.ipc.postMessage(JSON.stringify(data));
        }

        function greet() {
            send({
                action: "greet",
                name: document.getElementById("name").value,
            });
        }

        function systemInfo() {
            send({ action: "system" });
        }

        function calculate() {
            send({
                action: "calculate",
                a: Number(document.getElementById("a").value),
                b: Number(document.getElementById("b").value),
            });
        }

        window.receiveFromPython = function(data) {
            appendLog("Python", data.message);
            console.log("Received from Python:", data);
        };

        window.updateStats = function(stats) {
            for (const [key, value] of Object.entries(stats)) {
                const element = document.getElementById(key);
                if (element) element.textContent = value;
            }
        };

        appendLog("JavaScript", "IPC ready. Send a message to Python.");
    </script>
</body>
</html>
""")

window.center()


def update():
    stats = {
        "python": platform.python_version(),
        "os": platform.system(),
        "arch": platform.machine(),
        "cpu": os.cpu_count(),
        "pid": os.getpid(),
        "uptime": f"{time.monotonic() - started:.1f}s",
    }

    webview.evaluateScript(f"window.updateStats({json.dumps(stats)})")


event_loop_class = mod["_NodeEventLoop"]
print("Native integration:", event_loop_class.isSupported())

running = True


def on_prepare(timeout):
    global running
    running = app.pumpEvents(min(timeout, 16))


integration = event_loop_class(on_prepare, True)

try:
    while running:
        poll()

        if window.isDisposed():
            break

        now = time.monotonic()

        if running and now - last_update >= 0.25:
            update()
            last_update = now

        time.sleep(0.001)

finally:
    integration.close()
    app.exit()
    poll()
