import sys
from pathlib import Path

from pineapple import dlopen

canvas_mod = dlopen(sys.argv[1])
canvas = canvas_mod.CanvasElement(640, 360)
ctx = canvas.getContext("2d")

ctx.fillStyle = "#222222"
ctx.fillRect(0, 0, 640, 360)
ctx.fillStyle = "#ffcc33"
ctx.fillRect(64, 64, 512, 232)

Path("canvas.png").write_bytes(bytes(canvas.encodeSync("png")))
