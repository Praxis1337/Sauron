"""Sauron app icon: Community Orbit, in the Praxis club's ring style.

Render the 1024 px master: python3 assets/icon-source.py assets/sauron-app-icon-v4.png
Then sauron.png (512 px) and sauron-128.rgba (raw 128x128 RGBA) are resized from it."""
import math, sys, random
from PIL import Image, ImageDraw, ImageFilter
N, K = 1024, 2          # master size, supersampling
n = N*K; C = n/2
def L(): return Image.new("RGBA", (n, n), (0,0,0,0))
def lerp(a,b,t): return tuple(round(a[i]+(b[i]-a[i])*t) for i in range(len(a)))
def u(v): return v*K*2   # design units are a 512 grid
TILE = [u(24), u(24), n-u(24), n-u(24)]; RAD = u(112)

# Tile: deep indigo, light from the top, a faint stipple like the club logo.
grad = Image.new("RGBA", (1, n))
for y in range(n): grad.putpixel((0,y), lerp((44,38,96), (10,8,28), (y/n)**0.9)+(255,))
grad = grad.resize((n, n))
random.seed(7)
noise = Image.effect_noise((n//4, n//4), 64).resize((n, n), Image.NEAREST).convert("L")
grain = Image.merge("RGBA", (noise, noise, noise, Image.new("L", (n,n), 255)))
grad = Image.blend(grad, grain, 0.035)
mask = Image.new("L", (n,n), 0); ImageDraw.Draw(mask).rounded_rectangle(TILE, radius=RAD, fill=255)
art = L(); art.paste(grad, (0,0), mask)

def glow(color, r, blur):
    g = L(); ImageDraw.Draw(g).ellipse([C-u(r), C-u(r), C+u(r), C+u(r)], fill=color)
    return g.filter(ImageFilter.GaussianBlur(u(blur)))
art = Image.alpha_composite(art, glow((140,120,255,90), 150, 60))

# Orbit: an ellipse tilted -32 degrees. Its back half passes behind the ring.
TILT, RX, RY = math.radians(-32), 218, 62
def on_orbit(deg):
    x0, y0 = RX*math.cos(math.radians(deg)), RY*math.sin(math.radians(deg))
    return (C + u(x0*math.cos(TILT) - y0*math.sin(TILT)), C + u(x0*math.sin(TILT) + y0*math.cos(TILT)))
def orbit_half(front, color, width):
    o = L(); d = ImageDraw.Draw(o)
    steps = 240
    pts = [on_orbit(a) for a in [ (0 if front else 180) + 180*i/steps for i in range(steps+1)]]
    d.line(pts, fill=color, width=round(u(width)), joint="curve")
    return o
art = Image.alpha_composite(art, orbit_half(False, (210,205,255,120), 5))

d = ImageDraw.Draw(art)
# Faint outer arcs, the club logo's broken outer ring.
def arc(r, a0, a1, w, color): d.arc([C-u(r), C-u(r), C+u(r), C+u(r)], a0, a1, fill=color, width=round(u(w)))
arc(196, 200, 262, 8, (170,160,255,90)); arc(196, 20, 82, 8, (170,160,255,90))

# Segmented ring: the campus, its windows lit from the top left.
def segment(r_in, r_out, a0, a1, color):
    pts = [(C + u(r_out)*math.cos(math.radians(a)), C + u(r_out)*math.sin(math.radians(a))) for a in [a0+(a1-a0)*t/10 for t in range(11)]]
    pts += [(C + u(r_in)*math.cos(math.radians(a)), C + u(r_in)*math.sin(math.radians(a))) for a in [a1-(a1-a0)*t/10 for t in range(11)]]
    d.polygon(pts, fill=color)
COUNT, GAP, START = 22, 5.2, -72
for i in range(COUNT):
    if i in (4, 15): continue          # two open windows
    a0 = START + i*360/COUNT + GAP/2; a1 = START + (i+1)*360/COUNT - GAP/2
    mid = math.radians((a0+a1)/2)
    light = (1 + math.cos(mid + math.radians(135))) / 2     # brightest toward the top left
    segment(118, 162, a0, a1, lerp((150,130,240,255), (232,226,255,255), light))
# Inner thin ring.
d.ellipse([C-u(104), C-u(104), C+u(104), C+u(104)], outline=(200,190,255,150), width=round(u(3)))

# Front half of the orbit: in front of the ring, behind the core.
art = Image.alpha_composite(art, orbit_half(True, (250,248,255,255), 6))
d = ImageDraw.Draw(art)

# Core: dark disc, lavender rim, soft inner light, and you.
d.ellipse([C-u(92), C-u(92), C+u(92), C+u(92)], fill=(12,10,26,255))
art = Image.alpha_composite(art, glow((120,100,255,70), 62, 18))
d = ImageDraw.Draw(art)
d.ellipse([C-u(92), C-u(92), C+u(92), C+u(92)], outline=(214,206,255,255), width=round(u(5)))
d.ellipse([C-u(24), C-u(54), C+u(24), C-u(6)], fill=(250,248,255,255))
d.chord([C-u(50), C+u(2), C+u(50), C+u(84)], 180, 360, fill=(250,248,255,255))
# Keep the figure inside the core.
core = Image.new("L", (n,n), 0); ImageDraw.Draw(core).ellipse([C-u(87), C-u(87), C+u(87), C+u(87)], fill=255)
ring_rim = L(); ImageDraw.Draw(ring_rim).ellipse([C-u(92), C-u(92), C+u(92), C+u(92)], outline=(214,206,255,255), width=round(u(5)))
art = Image.alpha_composite(art, ring_rim)

# Peers riding the orbit.
def peer(deg, r, color, alpha=255):
    x, y = on_orbit(deg)
    sh = L(); ImageDraw.Draw(sh).ellipse([x-u(r+6), y-u(r+6), x+u(r+6), y+u(r+6)], fill=(255,200,80,110))
    sh = sh.filter(ImageFilter.GaussianBlur(u(6)))
    return sh, (x, y, r, color, alpha)
dots = [peer(22, 17, (255,212,92)), peer(152, 17, (255,212,92)), peer(122, 12, (255,226,140))]
for sh, _ in dots: art = Image.alpha_composite(art, sh)
d = ImageDraw.Draw(art)
for _, (x, y, r, c, a) in dots:
    d.ellipse([x-u(r), y-u(r), x+u(r), y+u(r)], fill=c+(a,), outline=(14,12,30,a), width=round(u(3)))

# Clip to the tile, add a glossy top edge and a soft drop shadow.
out = L(); out.paste(art, (0,0), mask)
hl = L(); ImageDraw.Draw(hl).rounded_rectangle([TILE[0]+u(3), TILE[1]+u(3), TILE[2]-u(3), TILE[3]-u(3)], radius=RAD-u(3), outline=(255,255,255,36), width=round(u(3)))
out = Image.alpha_composite(out, hl)
shadow = L(); ImageDraw.Draw(shadow).rounded_rectangle([TILE[0]+u(6), TILE[1]+u(16), TILE[2]-u(6), TILE[3]+u(10)], radius=RAD, fill=(0,0,0,110))
final = Image.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(u(12))), out)
final = final.resize((N, N), Image.LANCZOS)
final.save(sys.argv[1])
