import json
import os
import platform
import time

from pynapil import dlopen, find_binding, poll

binding = find_binding("@webviewjs/webview")
print(f"Loading {binding}")

mod = dlopen(binding)

app = mod.Application()

window = app.createBrowserWindow(
    {
        "title": "Pynapil Desktop",
        "width": 1000,
        "height": 700,
        "visible": True,
        "resizable": True,
        "logical": True,
    }
)

webview = window.createWebview()

webview.loadHtml("""
<!DOCTYPE html>
<html>
<head>
    <meta charset="UTF-8">
    <style>
        * {
            box-sizing: border-box;
        }

        body {
            margin: 0;
            padding: 48px;
            background: #101114;
            color: #eeeeee;
            font-family: -apple-system, sans-serif;
        }

        h1 {
            font-size: 36px;
            font-weight: 600;
            letter-spacing: -1.5px;
            margin-bottom: 8px;
        }

        p {
            color: #999ca5;
        }

        .grid {
            display: grid;
            grid-template-columns: repeat(2, 1fr);
            gap: 16px;
            margin-top: 32px;
        }

        .card {
            background: #191b20;
            border: 1px solid #2c2f36;
            border-radius: 12px;
            padding: 24px;
        }

        .label {
            font-size: 13px;
            color: #999ca5;
            margin-bottom: 12px;
        }

        .value {
            font-size: 25px;
            font-weight: 500;
            overflow-wrap: anywhere;
        }

        .status {
            display: flex;
            align-items: center;
            gap: 8px;
            color: #79d9a2;
            margin-top: 28px;
            font-size: 14px;
        }

        .dot {
            width: 8px;
            height: 8px;
            background: #79d9a2;
            border-radius: 50%;
        }

        footer {
            margin-top: 36px;
            color: #686d79;
            font-family: monospace;
            font-size: 12px;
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
            <div class="label">Logical CPU cores</div>
            <div class="value" id="cpu">...</div>
        </div>

        <div class="card">
            <div class="label">Process ID</div>
            <div class="value" id="pid">...</div>
        </div>

        <div class="card">
            <div class="label">Application uptime</div>
            <div class="value" id="uptime">0s</div>
        </div>
    </div>

    <div class="status">
        <div class="dot"></div>
        Connected to Python
    </div>

    <footer>
        Native Node-API addon hosted directly by CPython.
    </footer>

    <script>
        window.updateStats = function(stats) {
            for (const [key, value] of Object.entries(stats)) {
                const element = document.getElementById(key);

                if (element) {
                    element.textContent = value;
                }
            }
        };
    </script>
</body>
</html>
""")

window.center()

started = time.monotonic()
last_update = 0


def update():
    stats = {
        "python": platform.python_version(),
        "os": platform.system(),
        "arch": platform.machine(),
        "cpu": os.cpu_count(),
        "pid": os.getpid(),
        "uptime": f"{time.monotonic() - started:.1f}s",
    }

    webview.evaluateScript(f"window.updateStats?.({json.dumps(stats)})")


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

        if running and not window.isDisposed():
            update()

        time.sleep(0.001)

finally:
    integration.close()
    app.exit()
    poll()
