import asyncio
import math
import random
import time
from pathlib import Path

from pynapil import dlopen, find_binding

def main():
    start = time.time()
    mod = dlopen(find_binding("@napi-rs/canvas"))

    WIDTH, HEIGHT = 1600, 1000

    canvas = mod.CanvasElement(WIDTH, HEIGHT)
    ctx = canvas.getContext("2d")

    rng = random.Random(42)
    TAU = math.tau


    def circle(x, y, radius, color):
        ctx.beginPath()
        ctx.arc(x, y, radius, 0, TAU)
        ctx.fillStyle = color
        ctx.fill()


    def glow(x, y, radius, color):
        gradient = ctx.createRadialGradient(x, y, 0, x, y, radius)
        gradient.addColorStop(0, color)
        gradient.addColorStop(1, "rgba(0, 0, 0, 0)")

        ctx.fillStyle = gradient
        ctx.fillRect(x - radius, y - radius, radius * 2, radius * 2)


    # Background

    sky = ctx.createLinearGradient(0, 0, 0, HEIGHT)
    sky.addColorStop(0, "#030510")
    sky.addColorStop(0.5, "#11142e")
    sky.addColorStop(1, "#573b59")

    ctx.fillStyle = sky
    ctx.fillRect(0, 0, WIDTH, HEIGHT)


    # Nebula

    for _ in range(100):
        x = rng.gauss(800, 350)
        y = rng.gauss(350, 120)
        radius = rng.uniform(80, 250)

        color = rng.choice([
            "rgba(100, 70, 220, 0.035)",
            "rgba(220, 70, 150, 0.025)",
            "rgba(40, 130, 255, 0.035)",
        ])

        glow(x, y, radius, color)


    # Stars

    for _ in range(2200):
        x = rng.uniform(0, WIDTH)
        y = rng.uniform(0, HEIGHT * 0.85)
        radius = rng.uniform(0.3, 1.6)
        opacity = rng.uniform(0.15, 0.9)

        circle(x, y, radius, f"rgba(230, 240, 255, {opacity})")


    # Bright stars

    for _ in range(35):
        x = rng.uniform(0, WIDTH)
        y = rng.uniform(0, 650)

        glow(x, y, 18, "rgba(160, 200, 255, 0.3)")
        circle(x, y, 2, "#ffffff")

        ctx.strokeStyle = "rgba(210, 230, 255, 0.5)"
        ctx.lineWidth = 0.8

        ctx.beginPath()
        ctx.moveTo(x - 8, y)
        ctx.lineTo(x + 8, y)
        ctx.moveTo(x, y - 8)
        ctx.lineTo(x, y + 8)
        ctx.stroke()


    # Planet

    px, py, pr = 1050, 360, 215

    glow(px, py, 320, "rgba(100, 150, 255, 0.25)")


    def draw_rings(start, end):
        ctx.save()
        ctx.translate(px, py)
        ctx.rotate(-0.32)
        ctx.scale(1, 0.28)

        for radius in range(260, 410, 3):
            opacity = rng.uniform(0.08, 0.45)

            ctx.beginPath()
            ctx.arc(0, 0, radius, start, end)
            ctx.strokeStyle = f"rgba(195, 185, 240, {opacity})"
            ctx.lineWidth = rng.uniform(1, 3)
            ctx.stroke()

        ctx.restore()


    # Rings behind the planet

    draw_rings(math.pi, TAU)


    # Planet surface

    ctx.save()

    ctx.beginPath()
    ctx.arc(px, py, pr, 0, TAU)
    ctx.clip()

    surface = ctx.createRadialGradient(
        px - 95, py - 110, 10,
        px, py, pr * 1.25,
    )

    surface.addColorStop(0, "#e6c9ff")
    surface.addColorStop(0.3, "#9b91d4")
    surface.addColorStop(0.65, "#494675")
    surface.addColorStop(1, "#090d20")

    ctx.fillStyle = surface
    ctx.fillRect(px - pr, py - pr, pr * 2, pr * 2)


    # Atmospheric bands

    for i in range(100):
        y = py - pr + i * (pr * 2 / 100)
        amplitude = rng.uniform(4, 18)

        ctx.beginPath()
        ctx.moveTo(px - pr, y)

        for x in range(int(px - pr), int(px + pr) + 1, 4):
            wave = math.sin(x * 0.015 + i * 0.08)
            ctx.lineTo(x, y + wave * amplitude)

        opacity = rng.uniform(0.03, 0.13)

        ctx.strokeStyle = f"rgba(235, 200, 255, {opacity})"
        ctx.lineWidth = rng.uniform(1, 6)
        ctx.stroke()


    # Planet shadow

    shadow = ctx.createLinearGradient(
        px - pr, py - pr,
        px + pr, py + pr,
    )

    shadow.addColorStop(0, "rgba(0, 0, 0, 0)")
    shadow.addColorStop(0.45, "rgba(0, 0, 0, 0)")
    shadow.addColorStop(1, "rgba(0, 0, 15, 0.95)")

    ctx.fillStyle = shadow
    ctx.fillRect(px - pr, py - pr, pr * 2, pr * 2)

    ctx.restore()


    # Atmospheric rim

    ctx.beginPath()
    ctx.arc(px, py, pr, 0, TAU)
    ctx.strokeStyle = "rgba(170, 190, 255, 0.4)"
    ctx.lineWidth = 2
    ctx.stroke()


    # Rings in front of the planet

    draw_rings(0, math.pi)


    # Distant horizon

    glow(500, 820, 420, "rgba(255, 130, 100, 0.2)")


    # Procedural mountain layers

    def mountains(base, amplitude, frequency, color, seed):
        noise = random.Random(seed)

        phases = [noise.uniform(0, TAU) for _ in range(4)]

        ctx.beginPath()
        ctx.moveTo(0, HEIGHT)

        for x in range(0, WIDTH + 5, 5):
            y = base

            for i in range(4):
                y += (
                    math.sin(
                        x * frequency * (2 ** i) + phases[i]
                    )
                    * amplitude
                    / (2 ** i)
                )

            ctx.lineTo(x, y)

        ctx.lineTo(WIDTH, HEIGHT)
        ctx.closePath()

        ctx.fillStyle = color
        ctx.fill()


    mountains(760, 55, 0.005, "#49415e", 1)
    mountains(810, 70, 0.007, "#302b47", 2)
    mountains(880, 80, 0.006, "#1a1c32", 3)
    mountains(950, 95, 0.009, "#080c1a", 4)


    # Foreground particles

    for _ in range(250):
        x = rng.uniform(0, WIDTH)
        y = rng.uniform(940, HEIGHT)

        circle(
            x, y,
            rng.uniform(0.4, 1.2),
            "rgba(160, 170, 220, 0.15)",
        )


    # Typography

    ctx.fillStyle = "#e4e8ff"
    ctx.font = "bold 64px sans-serif"
    ctx.fillText("KEPLER 186", 80, 120)

    ctx.font = "20px monospace"
    ctx.fillStyle = "#a0a9cc"
    ctx.fillText("EXOPLANET OBSERVATION / 0042", 84, 160)

    ctx.font = "16px monospace"
    ctx.fillText("DISTANCE: 582 LIGHT YEARS", 84, 195)


    # Export

    output = Path("canvas.png")
    img = canvas.encodeSync("png")
    end = time.time() - start
    output.write_bytes(bytes(img))

    print(f"Saved {output.resolve()} in {end:.2f} seconds")
    print(f"Image size: {WIDTH} x {HEIGHT}")
    print(f"File size: {output.stat().st_size / 1024:.1f} KB")

if __name__ == "__main__":
    main()