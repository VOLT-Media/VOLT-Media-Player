"""Build Volt's portable brand pack and update native launcher resources.

Run from any directory with Python, Pillow and fontTools installed.
"""
import json
from io import BytesIO
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
BRAND = ROOT / "resources/brand"
ANDROID = ROOT / "client/apps/android-web/src/main/res"
FONT = BRAND / "fonts/Unbounded-ExtraBold.ttf"
COLORS = dict(cyan="#5FD3D0", ink="#0B0C12", graphite="#16181F", steel="#2A2D38",
              fog="#A6AAB8", paper="#F4F5F0", spark="#FFB547", chartTeal="#1FAAA6",
              chartAmber="#D0821F", selected="#13282A", attentionBorder="#4A3A22")
CYAN, INK, PAPER = (COLORS[key] for key in ("cyan", "ink", "paper"))
TRI = [(32, 18), (82, 50), (32, 82)]
BOLT = [(63, 0), (37, 55), (54, 50.5), (39, 100), (67, 43), (50, 47.5)]
TRI_SVG = '<path d="M32 18L82 50 32 82Z" stroke="white" fill="white" stroke-width="10" stroke-linejoin="round"/>'
STRIKE_SVG = '<path d="M63 0L37 55 54 50.5 39 100 67 43 50 47.5Z" fill="black"/>'
MASK = f'<defs><mask id="charged-play" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100">{TRI_SVG}{STRIKE_SVG}</mask></defs>'
PACK = {}


def write_file(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def entry(name, value):
    if isinstance(value, Image.Image):
        buffer = BytesIO()
        value.save(buffer, format="PNG")
        value = buffer.getvalue()
    elif isinstance(value, str):
        value = value.encode()
    PACK[name] = value
    return value


def image_mark(size, color=CYAN):
    # Build the rounded stroke and punch the strike through its alpha channel.
    scale = max(4, 400 // size) * size / 100
    alpha = Image.new("L", (round(100 * scale),) * 2)
    draw = ImageDraw.Draw(alpha)
    def pts(points):
        return [(round(x * scale), round(y * scale)) for x, y in points]
    draw.polygon(pts(TRI), fill=255)
    draw.line(pts(TRI + TRI[:1]), fill=255, width=round(10 * scale))
    for x, y in TRI:
        draw.ellipse((round((x-5)*scale), round((y-5)*scale),
                      round((x+5)*scale), round((y+5)*scale)), fill=255)
    draw.polygon(pts(BOLT), fill=0)
    image = Image.new("RGBA", (size, size), color)
    image.putalpha(alpha.resize(image.size, Image.Resampling.LANCZOS))
    return image


def image_plate(width, height=None, background=INK, foreground=CYAN, fraction=.88):
    height = height or width
    plate = Image.new("RGB", (width,height), background)
    mark = image_mark(round(min(width,height)*fraction), foreground)
    plate.paste(mark, ((width-mark.width)//2, (height-mark.height)//2), mark)
    return plate


def lockup_bitmap(width,height):
    plate = Image.new("RGB",(width,height),INK)
    font = ImageFont.truetype(str(FONT), round(min(height*.42,width*.15)))
    draw = ImageDraw.Draw(plate)
    text_box = draw.textbbox((0,0),"VOLT",font=font)
    cap = text_box[3]-text_box[1]
    mark = image_mark(round(cap*1.45/.74))
    gap = round(cap*.3)
    start = round((width-(mark.width*.6+gap+text_box[2]))/2)
    plate.paste(mark, (round(start-mark.width*.27),(height-mark.height)//2), mark)
    draw.text((round(start+mark.width*.6+gap), (height-cap)//2-text_box[1]),
              "VOLT", fill=PAPER, font=font)
    return plate


def svg(view, content):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}">{content}</svg>\n'


def vector_mark(color):
    return MASK+f'<rect width="100" height="100" fill="{color}" mask="url(#charged-play)"/>'


def word_path():
    face = TTFont(FONT)
    glyphs = face.getGlyphSet()
    cmap = face.getBestCmap()
    unit = face["head"].unitsPerEm
    cap = face["OS/2"].sCapHeight
    acc = 0
    chunks = []
    for ch in "VOLT":
        glyph = glyphs[cmap[ord(ch)]]
        pen = SVGPathPen(glyphs)
        glyph.draw(pen)
        chunks.append(f'<path transform="translate({acc} 0)" d="{pen.getCommands()}"/>')
        acc += glyph.width-round(unit*.03)
    return ''.join(chunks), cap, acc+round(unit*.03)


def make_logos():
    word, cap, advance = word_path()
    for name,color in (("cyan",CYAN),("ink",INK),("white","#FFFFFF")):
        data = entry(f"logos/mark-{name}.svg",svg("0 0 100 100",vector_mark(color)))
        entry(f"logos/mark-{name}-1024.png",image_mark(1024,color))
        if name == "cyan":
            write_file(BRAND/"volt-mark.svg",data)
    h = 74/1.45
    scale = h/cap
    word_body = f'<g transform="scale({scale} {-scale})">{word}</g>'
    for name,mark,text in (("dark",CYAN,PAPER),("light",INK,INK),
                           ("mono-white","#FFFFFF","#FFFFFF"),("mono-ink",INK,INK)):
        x = 87+.3*h
        content = vector_mark(mark)+f'<g fill="{text}" transform="translate({x} {50+h/2})">{word_body}</g>'
        data = entry(f"logos/lockup-{name}.svg",svg(f"23 8 {x+advance*scale-19} 84",content))
        if name == "dark":
            write_file(BRAND/"volt-lockup.svg",data)
    entry("logos/wordmark.svg",svg(f"0 0 {advance} {cap}",f'<g fill="{INK}" transform="translate(0 {cap}) scale(1 -1)">{word}</g>'))
    entry("logos/stacked.svg",svg("0 0 220 175",f'<g transform="translate(51 0)">{vector_mark(CYAN)}</g><g transform="translate({(220-advance*scale)/2} 155)" fill="{PAPER}">{word_body}</g>'))


def make_apple():
    variants = [("default",INK,CYAN),("dark",COLORS["graphite"],CYAN),("tinted","#171717","#EEEEEE")]
    entries=[]
    for mode,bg,fg in variants:
        filename=f"AppIcon-{mode}.png"
        data=entry("ios/AppIcon.appiconset/"+filename,image_plate(1024,background=bg,foreground=fg))
        item=dict(filename=filename,idiom="universal",size="1024x1024",platform="ios")
        if mode!="default":
            item["appearances"]=[dict(appearance="luminosity",value=mode)]
        entries.append(item)
    entry("ios/AppIcon.appiconset/Contents.json",json.dumps(dict(images=entries,info=dict(author="xcode",version=1)),indent=2))
    for pt in [16,32,128,256,512]:
        for mul in [1,2]:
            suffix="@2x" if mul==2 else ""
            entry(f"macos/Volt.iconset/icon_{pt}x{pt}{suffix}.png",image_plate(pt*mul))
    apple_icons = ROOT / "client/apps/apple-web/Volt/Assets.xcassets/AppIcon.appiconset"
    for icon in json.loads((apple_icons / "Contents.json").read_text())["images"]:
        size = int(icon["size"].split("x")[0]) * int(icon.get("scale", "1x")[:-1])
        image_plate(size).save(apple_icons / icon["filename"])
    for w,h in [(400,240),(1280,768)]:
        entry(f"tvos/{w}x{h}/Back.png",Image.new("RGB",(w,h),INK))
        layer=Image.new("RGBA",(w,h))
        mark=image_mark(round(h*.84));layer.alpha_composite(mark,((w-mark.width)//2,(h-mark.height)//2))
        entry(f"tvos/{w}x{h}/Front.png",layer)
    for w in [1920,2320]:
        entry(f"tvos/TopShelf-{w}x720.png",lockup_bitmap(w,720))


def make_android():
    colors='<resources><color name="volt_launcher_background">#0B0C12</color></resources>\n'
    write_file(ANDROID/"values/volt_launcher_colors.xml",entry("android/values/colors.xml",colors))
    for density,mult in (("mdpi",1),("hdpi",1.5),("xhdpi",2),("xxhdpi",3),("xxxhdpi",4)):
        folder="mipmap-"+density
        for name in ["ic_launcher","ic_launcher_round","volt_foreground","volt_monochrome","volt_launch_mark"]:
            if name in ["ic_launcher","ic_launcher_round"]:
                size=round(48*mult);im=image_plate(size)
                if name.endswith("round"):
                    mask=Image.new("L",(size*4,)*2);ImageDraw.Draw(mask).ellipse((0,0,size*4-1,size*4-1),fill=255)
                    im.putalpha(mask.resize((size,size),Image.Resampling.LANCZOS))
            elif name=="volt_launch_mark":im=image_mark(round(96*mult))
            else:
                size=round(108*mult);im=Image.new("RGBA",(size,size))
                mark=image_mark(round(68*mult),"#FFFFFF" if name=="volt_monochrome" else CYAN)
                im.alpha_composite(mark,((size-mark.width)//2,(size-mark.height)//2))
            data=entry(f"android/{folder}/{name}.png",im)
            write_file(ANDROID/folder/(name+".png"),data)
    for version in [26,33]:
        mono='<monochrome android:drawable="@mipmap/volt_monochrome"/>' if version==33 else ''
        xml=f'<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><background android:drawable="@color/volt_launcher_background"/><foreground android:drawable="@mipmap/volt_foreground"/>{mono}</adaptive-icon>\n'
        for name in ["ic_launcher","ic_launcher_round"]:
            path=f"mipmap-anydpi-v{version}/{name}.xml"
            write_file(ANDROID/path,entry("android/"+path,xml))
    entry("android/PlayStore-512.png",image_plate(512))
    data=entry("android-tv/launcher-320x180.png",lockup_bitmap(320,180))
    write_file(ANDROID/"drawable-nodpi/volt_launcher_banner.png",data)


def make_web_windows():
    source=image_plate(256)
    ico=BytesIO();source.save(ico,format="ICO",sizes=[(s,s) for s in [16,24,32,48,64,128,256]])
    for name in ["windows/volt.ico","web/favicon.ico"]:entry(name,ico.getvalue())
    web=ROOT/"client/packages/web-ui/assets"
    write_file(web/"favicon.ico",ico.getvalue())
    mark=image_mark(512)
    for fmt in ["png","webp","avif"]:mark.save(web/f"volt-transparent.{fmt}",lossless=True)
    write_file(web/"volt.svg",PACK["logos/mark-cyan.svg"])
    for name,w,h in [("Square44x44Logo",44,44),("Square150x150Logo",150,150),("Wide310x150Logo",310,150),("StoreLogo",50,50)]:
        entry("windows/"+name+".png",image_plate(w,h))
    entry("web/favicon.svg",PACK["logos/mark-cyan.svg"])
    for name,size in [("apple-touch-icon",180),("pwa-192",192),("pwa-512",512),("pwa-maskable",512)]:
        entry(f"web/{name}.png",image_plate(size,fraction=.7 if name.endswith("maskable") else .88))
    write_file(web/"apple-touch-icon.png",PACK["web/apple-touch-icon.png"])
    entry("web/site.webmanifest",json.dumps(dict(name="Volt",short_name="Volt",start_url="./",display="standalone",background_color=INK,theme_color=INK,icons=[
        dict(src=f"pwa-{size}.png",sizes=f"{size}x{size}",type="image/png") for size in [192,512]
    ]+[dict(src="pwa-maskable.png",sizes="512x512",type="image/png",purpose="maskable")]),indent=2))
    entry("web/head.html",'<link rel="icon" href="favicon.svg" type="image/svg+xml">\n<link rel="apple-touch-icon" href="apple-touch-icon.png">\n<link rel="manifest" href="site.webmanifest">\n<meta name="theme-color" content="#0B0C12">\n')
    entry("web/og-image.png",lockup_bitmap(1200,630))


def make_extras():
    for name,w,h in [("phone",1290,2796),("tablet-portrait",1668,2388),("tablet-landscape",2388,1668),("tv-1080p",1920,1080),("tv-4k",3840,2160)]:
        entry("splash/"+name+".png",image_plate(w,h,fraction=.37))
    entry("splash/android12-icon.png",image_mark(288))
    paths=dict(play="M7 4L20 12 7 20Z",pause="M8 5V19M16 5V19",library="M4 4V20M9 4V20M13 5L18 20",search="M16 16L21 21M18 10A8 8 0 1 1 2 10A8 8 0 0 1 18 10Z",music="M9 17V6L20 4V15M9 17A3 3 0 1 1 3 17A3 3 0 0 1 9 17ZM20 15A3 3 0 1 1 14 15A3 3 0 0 1 20 15Z",bolt="M14 2L5 14H12L10 22L20 9H13Z",cast="M3 17Q7 17 7 21M3 12Q12 12 12 21M3 7V4H21V18H16",home="M3 10L12 3L21 10V21H15V14H9V21H3Z",settings="M6 3V21M18 3V21M2 8H10M14 16H22")
    for name,path in paths.items():
        entry(f"glyphs/{name}.svg",svg("0 0 24 24",f'<path d="{path}" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>'))
    entry("tokens/tokens.json",json.dumps(COLORS,indent=2))
    entry("tokens/tokens.css",":root {\n"+''.join(f"  --volt-{k}: {v};\n" for k,v in COLORS.items())+"}\n")
    entry("tokens/tailwind.preset.js","module.exports = { theme: { extend: { colors: { volt: require('./tokens.json') } } } };\n")
    entry("licenses/OFL-Unbounded.txt",(BRAND/"fonts/OFL-Unbounded.txt").read_bytes())


def main():
    make_logos()
    make_apple()
    make_android()
    make_web_windows()
    make_extras()
    with ZipFile(BRAND/"Volt-Assets.zip", "w") as archive:
        for name,data in sorted(PACK.items()):
            record=ZipInfo(name,(2026,12,5,0,0,0))
            archive.writestr(record,data,compress_type=ZIP_DEFLATED)
    print(f"Built {len(PACK)} assets")


if __name__=="__main__":
    main()
