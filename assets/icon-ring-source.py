"""BeauCold app icon, "One app to rule them all" variant.

The Community Orbit icon (icon-source.py) with a heavy gold ring around the
core: a plain, domed band modelled in 3D and lit like polished gold, glowing
script on its outer face and inner wall. The script is an original flowing
calligraphy, not a real alphabet or text, so the mark stays BeauCold's own.

Render the 1024 px master: python3 assets/icon-ring-source.py assets/beaucold-app-icon-ring.png
"""
import math, sys, random
from PIL import Image, ImageDraw, ImageFilter

N, K = 1024, 2          # master size, supersampling
n = N*K; C = n/2
def L(): return Image.new("RGBA", (n, n), (0,0,0,0))
def lerp(a,b,t): return tuple(round(a[i]+(b[i]-a[i])*t) for i in range(len(a)))
def u(v): return v*K*2   # design units are a 512 grid
TILE = [u(24), u(24), n-u(24), n-u(24)]; RAD = u(112)

# Tile: deep indigo, light from the top, a faint stipple.
grad = Image.new("RGBA", (1, n))
for y in range(n): grad.putpixel((0,y), lerp((44,38,96), (10,8,28), (y/n)**0.9)+(255,))
grad = grad.resize((n, n))
random.seed(7)
noise = Image.effect_noise((n//4, n//4), 64).resize((n, n), Image.NEAREST).convert("L")
grain = Image.merge("RGBA", (noise, noise, noise, Image.new("L", (n,n), 255)))
grad = Image.blend(grad, grain, 0.035)
mask = Image.new("L", (n,n), 0); ImageDraw.Draw(mask).rounded_rectangle(TILE, radius=RAD, fill=255)
art = L(); art.paste(grad, (0,0), mask)

def glow(color, r, blur, cx=None, cy=None):
    cx = C if cx is None else cx; cy = C if cy is None else cy
    g = L(); ImageDraw.Draw(g).ellipse([cx-u(r), cy-u(r), cx+u(r), cy+u(r)], fill=color)
    return g.filter(ImageFilter.GaussianBlur(u(blur)))
art = Image.alpha_composite(art, glow((140,120,255,90), 150, 60))

# ------------------------------------------------------------------ the ring
# Ring axis = z. Cross-section: a superellipse, domed outside, nearly flat inside.
RC, A, B = 186, 15, 40           # mid radius, half thickness, half height
N_OUT, N_IN = 2.4, 5.0
ELEV = math.radians(52)          # how far the ring is tipped toward us
TILT = math.radians(-30)         # long axis, lower left to upper right
SHIFT = 26                       # ring centre sits a little below the core

def view(x, y, z):
    """Model -> view space: x right, y up, z toward the viewer."""
    return (x, y*math.cos(ELEV) + z*math.sin(ELEV), -y*math.sin(ELEV) + z*math.cos(ELEV))
def screen(v):
    x, y = v[0], -v[1] + SHIFT
    return (C + u(x*math.cos(TILT) - y*math.sin(TILT)), C + u(x*math.sin(TILT) + y*math.cos(TILT)))

def section(phi):
    """Point and outward normal of the cross-section at phi (0 = outside, pi = inside)."""
    def pt(phi):
        c, s = math.cos(phi), math.sin(phi)
        nexp = N_OUT if c >= 0 else N_IN
        return (RC + A*math.copysign(abs(c)**(2/nexp), c), B*math.copysign(abs(s)**(2/nexp), s))
    r, z = pt(phi)
    e = 1e-3
    r1, z1 = pt(phi+e); r0, z0 = pt(phi-e)
    tr, tz = r1-r0, z1-z0; l = math.hypot(tr, tz) or 1
    return r, z, tz/l, -tr/l          # normal = tangent turned clockwise (outward)

def surface(a, phi):
    r, z, nr, nz = section(phi)
    p = view(r*math.cos(a), r*math.sin(a), z)
    nv = view(nr*math.cos(a), nr*math.sin(a), nz)
    return p, nv

# Gold: an environment reflection (bright sky, dark horizon, warm fire below)
# tinted gold, with white-hot specular peaks.
ENV = [(-1.0, 0.62), (-0.55, 0.92), (-0.2, 0.55), (0.05, 0.30), (0.3, 0.78), (0.6, 1.05), (1.0, 1.15)]
def env(y):
    for (y0, v0), (y1, v1) in zip(ENV, ENV[1:]):
        if y <= y1: return v0 + (v1-v0)*(y-y0)/(y1-y0)
    return ENV[-1][1]
GOLD = [(40,22,2), (118,72,10), (196,140,30), (240,194,70), (255,226,130), (255,244,200), (255,253,242)]
def gold(t):
    t = max(0.0, min(1.0, t/1.15)) * (len(GOLD)-1)
    i = min(int(t), len(GOLD)-2)
    return lerp(GOLD[i], GOLD[i+1], t-i)
LIGHT = (-0.45, 0.75, 0.48)        # top left, in front
def shade(nv, inner):
    """inner: 0 on the outer face, rising to 1 on the inner wall."""
    nx, ny, nz = nv
    # Reflection of the view direction (0, 0, 1) about the normal.
    rx, ry, rz = 2*nz*nx, 2*nz*ny, 2*nz*nz - 1
    # Measured against screen-up, so the "sky" stays above the tile.
    up = rx*math.sin(-TILT) + ry*math.cos(-TILT)
    v = env(up) * (0.78 + 0.22*rz)
    spec = max(0.0, rx*LIGHT[0] + ry*LIGHT[1] + rz*LIGHT[2]) ** 40
    col = gold(v + 0.6*spec)
    # The inside glows from the fire of the script.
    col = lerp(col, (255,128,34), 0.28*inner)
    return col

A_STEPS, P_STEPS = 480, 96
def ring_quads():
    quads = []
    for i in range(A_STEPS):
        a0 = 2*math.pi*i/A_STEPS; a1 = 2*math.pi*(i+1)/A_STEPS
        for j in range(P_STEPS):
            f0 = 2*math.pi*j/P_STEPS; f1 = 2*math.pi*(j+1)/P_STEPS
            am, fm = (a0+a1)/2, (f0+f1)/2
            pm, nv = surface(am, fm)
            if nv[2] <= 0: continue                         # facing away
            pts = [screen(surface(a, f)[0]) for a, f in ((a0, f0), (a1+0.002, f0), (a1+0.002, f1+0.002), (a0, f1+0.002))]
            inner = max(0.0, min(1.0, -math.cos(fm)/0.6))
            quads.append((pm[2], inner > 0.5, pts, shade(nv, inner)))
    quads.sort(key=lambda q: q[0])
    return quads
QUADS = ring_quads()
def ring_layer(near):
    """near=False: the far half (inner wall), True: the near half, None: all of it."""
    o = L(); d = ImageDraw.Draw(o)
    for depth, inner, pts, col in QUADS:
        # The inner wall always belongs behind: the outer face covers its ends.
        if near is None or (depth > 0 and not inner) == near:
            d.polygon(pts, fill=col+(255,))
    return o

# --------------------------------------------------------------- the script
def catmull(points, k=10):
    out = []
    p = [points[0]] + points + [points[-1]]
    for i in range(1, len(p)-2):
        for s in range(k):
            t = s/k; t2, t3 = t*t, t*t*t
            out.append(tuple(0.5*((2*p[i][c]) + (-p[i-1][c]+p[i+1][c])*t + (2*p[i-1][c]-5*p[i][c]+4*p[i+1][c]-p[i+2][c])*t2 + (-p[i-1][c]+3*p[i][c]-3*p[i+1][c]+p[i+2][c])*t3) for c in (0, 1)))
    out.append(points[-1])
    return out
# Cursive letters in a unit box (x along the band, y up). Each starts and
# ends on the baseline so a word is one continuous, flowing stroke.
LETTERS = [
    [(0,-0.1),(0.3,0.3),(0.5,0.5),(0.62,0.32),(0.4,0.0),(0.28,-0.3),(0.55,-0.42),(0.8,-0.25),(1,-0.1)],   # loop
    [(0,-0.1),(0.55,0.2),(0.62,0.38),(0.38,0.42),(0.16,0.12),(0.22,-0.3),(0.5,-0.42),(0.78,-0.28),(1,-0.1)],  # bowl
    [(0,-0.1),(0.14,0.22),(0.28,0.3),(0.4,-0.1),(0.48,-0.4),(0.6,0.0),(0.72,0.3),(0.86,0.2),(1,-0.1)],     # wave
    [(0,-0.1),(0.3,0.1),(0.42,0.5),(0.36,0.68),(0.24,0.5),(0.36,0.0),(0.44,-0.4),(0.7,-0.36),(1,-0.1)],    # tall stem
    [(0,-0.1),(0.3,0.08),(0.48,-0.2),(0.5,-0.6),(0.32,-0.66),(0.3,-0.4),(0.6,-0.15),(1,-0.1)],            # descender
    [(0,-0.1),(0.3,0.16),(0.55,0.3),(0.7,0.08),(0.55,-0.26),(0.3,-0.2),(0.4,-0.04),(1,-0.1)],             # o
    [(0,-0.1),(0.4,-0.05),(0.66,0.2),(0.6,0.44),(0.38,0.4),(0.36,0.16),(0.56,0.06),(0.72,-0.24),(1,-0.1)], # swirl
]
MARKS = [
    [[(0.30,0.60),(0.34,0.72)], [(0.46,0.62),(0.48,0.76)], [(0.62,0.60),(0.60,0.72)]],   # three ticks
    [[(0.25,0.62),(0.40,0.72),(0.55,0.60),(0.72,0.68)]],                                 # tilde
    [[(0.46,0.60),(0.38,0.70),(0.50,0.78),(0.58,0.68)]],                                 # small curl
    [], [], [],
]
SLANT = 0.22                              # italic shear
YSCALE = 0.78                             # letter height on the band

def script_strokes(seed, a_from, a_to, inner):
    """Strokes as lists of (angle, height) on the band, height in [-1, 1].
    Inner-wall script runs the other way so it reads left to right too."""
    random.seed(seed)
    sign = -1 if inner else 1
    w = 25 / RC                           # letter width in radians
    start = a_to if inner else a_from
    end = a_to - a_from
    place = lambda x, y: (start + sign*(x + SLANT*y*w), y*YSCALE)
    strokes, pos = [], 0.0
    while True:
        letters = random.randint(2, 4)
        if pos + w*(letters + 1.4) > end: break
        # Lead-in curl, the letters, all as one stroke.
        word = [(pos, 0.1), (pos + 0.25*w, 0.45), (pos + 0.5*w, 0.1)]
        x = pos + 0.5*w
        for _ in range(letters):
            for lx, ly in random.choice(LETTERS)[1:]:
                word.append((x + lx*w, ly))
            for mark in random.choice(MARKS):
                strokes.append([place(x + mx*w, my) for mx, my in mark])
            x += w
        strokes.append([place(px, py) for px, py in catmull(word, 10)])
        # A long swash under the word, curling up at its end.
        swash = [(pos + 0.1*w, -0.62), (pos + (x-pos)*0.5, -0.86), (x + 0.35*w, -0.7), (x + 0.6*w, -0.45), (x + 0.42*w, -0.32), (x + 0.3*w, -0.45)]
        strokes.append([place(px, py) for px, py in catmull(swash, 14)])
        pos = x + 1.0*w
    return strokes

def band_point(a, h, inner):
    """A point on the face of the band at angle a and height h (-1..1)."""
    s = math.asin(max(-1, min(1, h*0.8)))
    return surface(a, math.pi - s if inner else s)

NIB = math.radians(40)                   # broad pen: thick down-strokes, thin hairlines
def pen(d, run, width, color, nib):
    if not nib:
        d.line(run, fill=color, width=round(u(width)), joint="curve"); return
    for (x0, y0), (x1, y1) in zip(run, run[1:]):
        t = abs(math.sin(math.atan2(y1-y0, x1-x0) - NIB))
        r = u(width)*(0.28 + 0.9*t)/2
        steps = max(1, int(math.hypot(x1-x0, y1-y0)/max(r*0.5, 1)))
        for k in range(steps+1):
            x, y = x0 + (x1-x0)*k/steps, y0 + (y1-y0)*k/steps
            d.ellipse([x-r, y-r, x+r, y+r], fill=color)

def script_layer(width, color, seed, a_from, a_to, inner, blur=0, nib=False):
    o = L(); d = ImageDraw.Draw(o)
    for stroke in script_strokes(seed, a_from, a_to, inner):
        run = []
        for a, h in stroke:
            p, nv = band_point(a, h, inner)
            if nv[2] > 0.12:
                run.append(screen(p))
            else:
                if len(run) > 1: pen(d, run, width, color, nib)
                run = []
        if len(run) > 1: pen(d, run, width, color, nib)
    return o.filter(ImageFilter.GaussianBlur(u(blur))) if blur else o

def script(seed, a_from, a_to, inner, strength=1.0):
    s = strength
    out = script_layer(6, (255,110,14,round(70*s)), seed, a_from, a_to, inner, 6)
    heat = script_layer(3.0, (255,150,36,round(200*s)), seed, a_from, a_to, inner, 2.2, nib=True)
    out = Image.alpha_composite(Image.alpha_composite(out, heat), heat)
    return Image.alpha_composite(out, script_layer(1.9, (255,238,176,round(255*s)), seed, a_from, a_to, inner, nib=True))

# ------------------------------------------------------------------ compose
d = ImageDraw.Draw(art)
def arc(r, a0, a1, w, color): d.arc([C-u(r), C-u(r), C+u(r), C+u(r)], a0, a1, fill=color, width=round(u(w)))
arc(214, 200, 262, 8, (170,160,255,90)); arc(214, 20, 82, 8, (170,160,255,90))

# Segmented ring, lit from the top left.
def segment(r_in, r_out, a0, a1, color):
    pts = [(C + u(r_out)*math.cos(math.radians(a)), C + u(r_out)*math.sin(math.radians(a))) for a in [a0+(a1-a0)*t/10 for t in range(11)]]
    pts += [(C + u(r_in)*math.cos(math.radians(a)), C + u(r_in)*math.sin(math.radians(a))) for a in [a1-(a1-a0)*t/10 for t in range(11)]]
    d.polygon(pts, fill=color)
COUNT, GAP, START = 22, 5.2, -72
for i in range(COUNT):
    a0 = START + i*360/COUNT + GAP/2; a1 = START + (i+1)*360/COUNT - GAP/2
    mid = math.radians((a0+a1)/2)
    light = (1 + math.cos(mid + math.radians(135))) / 2
    segment(118, 162, a0, a1, lerp((150,130,240,255), (232,226,255,255), light))

# The whole ring in one depth-sorted pass, then the core, then the near half
# again only where it crosses the core, so the two halves never seam.
art = Image.alpha_composite(art, glow((255,120,30,70), 150, 50, *screen(view(0, RC*0.6, 0))))
near = ring_layer(True)
shadow = Image.new("RGBA", (n, n), (0,0,0,0))
shadow.paste((6,4,16,170), (0,0), near.split()[3])
art = Image.alpha_composite(art, shadow.filter(ImageFilter.GaussianBlur(u(7))).transform((n,n), Image.AFFINE, (1,0,0,0,1,-u(6))))
art = Image.alpha_composite(art, ring_layer(None))
art = Image.alpha_composite(art, script(11, math.radians(22), math.radians(158), True, 0.85))
front_script = script(1937, math.radians(-172), math.radians(-8), False)
art = Image.alpha_composite(art, front_script)

# Core: dark disc, lavender rim, soft inner light, and you.
d = ImageDraw.Draw(art)
d.ellipse([C-u(92), C-u(92), C+u(92), C+u(92)], fill=(12,10,26,255))
art = Image.alpha_composite(art, glow((120,100,255,70), 62, 18))
d = ImageDraw.Draw(art)
d.ellipse([C-u(24), C-u(54), C+u(24), C-u(6)], fill=(250,248,255,255))
d.chord([C-u(50), C+u(2), C+u(50), C+u(84)], 180, 360, fill=(250,248,255,255))
rim_l = L(); ImageDraw.Draw(rim_l).ellipse([C-u(92), C-u(92), C+u(92), C+u(92)], outline=(214,206,255,255), width=round(u(5)))
art = Image.alpha_composite(art, rim_l)

# Where the near half crosses the core, put it back on top.
core_area = Image.new("L", (n, n), 0)
ImageDraw.Draw(core_area).ellipse([C-u(98), C-u(98), C+u(98), C+u(98)], fill=255)
over = Image.alpha_composite(near, front_script)
over.putalpha(Image.composite(over.split()[3], Image.new("L", (n, n), 0), core_area))
art = Image.alpha_composite(art, over)

# Clip to the tile, add a glossy top edge and a soft drop shadow.
out = L(); out.paste(art, (0,0), mask)
hl = L(); ImageDraw.Draw(hl).rounded_rectangle([TILE[0]+u(3), TILE[1]+u(3), TILE[2]-u(3), TILE[3]-u(3)], radius=RAD-u(3), outline=(255,255,255,36), width=round(u(3)))
out = Image.alpha_composite(out, hl)
drop = L(); ImageDraw.Draw(drop).rounded_rectangle([TILE[0]+u(6), TILE[1]+u(16), TILE[2]-u(6), TILE[3]+u(10)], radius=RAD, fill=(0,0,0,110))
final = Image.alpha_composite(drop.filter(ImageFilter.GaussianBlur(u(12))), out)
final = final.resize((N, N), Image.LANCZOS)
final.save(sys.argv[1])
