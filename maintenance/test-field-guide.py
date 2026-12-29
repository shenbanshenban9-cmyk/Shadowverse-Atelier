"""Exercise the actual PC and Android field editors in an isolated Chromium profile.

Usage: python test-field-guide.py --browser PATH --frames DIR --out DIR
The frames directory contains the locally cached frame/mask PNGs, not game data
to ship with the test. All network access in this test is fulfilled locally.
"""
import argparse
import base64
import re
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
DESK = ROOT / "desktop_app"
ANDROID = ROOT / "android_app/assets"
PREP = r"""
const uv0=[.68,.68,.16,.16,.56,.56,.22,.22,.82,.82,.09,-.03];
const originals=uv0.slice();
const modal=document.querySelector('dialog'),idx=0,cards=[{rar:4}];
const artHint=document.createElement("p"),syncCurrent=document.createElement("button");
const slots=[0,1].map(state=>({art:'101',variant:1,label:"异画 1 · 卡面",state,path:'fixture'}));
const urls=[], d={follower:true,rarity:4};
const fixture=document.createElement("canvas");
fixture.width=848;fixture.height=1024;
const context=fixture.getContext("2d");
context.fillStyle="#101319";context.fillRect(0,0,848,1024);
context.strokeStyle="#283040";context.lineWidth=2;
for(let i=0;i<1024;i+=64){
 context.beginPath();context.moveTo(i,0);context.lineTo(i,1024);context.stroke();
 context.beginPath();context.moveTo(0,i);context.lineTo(848,i);context.stroke();
}
context.fillStyle="#000";context.fillRect(304,90,232,800);
context.fillStyle="#333";context.fillRect(410,498,28,28);
for(const [x,y,c] of [[0,0,"#75CAFF"],[784,0,"#ffad75"],[0,960,"#e395e2"],[784,960,"#a4f7a9"]]){
 context.fillStyle=c;context.fillRect(x,y,64,64);
}
const picture=()=>fixture.toDataURL();
const loadImage=async url=>{
 if(!url.includes("frame2d_"))return fixture;
 const name=url.split(/=|\//).pop().replace(/\.png$/,"");
 const img=new Image();img.src=FRAMES[name];await img.decode();return img;
};
const loadPicture=loadImage,isFace=()=>true;
const fetch=async()=>({ok:true,json:async()=>uv0.slice()});
const Atelier={fields:()=>JSON.stringify({current:uv0,original:originals}),saveFields:(id,p)=>{window.saved=JSON.parse(p)}};
function detail(){window.saved=variantFieldEdits[1].after}
"""
PIXELS = r"""canvas=>{
const ctx=canvas.getContext("2d");
const sample=(x,y)=>Array.from(ctx.getImageData(x,y,1,1).data);
const data=ctx.getImageData(0,0,660,792).data;
let blue=0,red=0;
for(let i=0;i<data.length;i+=4) {
 if(data[i+2]>120 && data[i+2]-data[i]>90)blue++;
 if(data[i]>115 && data[i]-data[i+2]>90)red++;
}
return {s:[sample(28,28),sample(625,28),sample(28,760),sample(625,760)],inside:sample(330,396),blue,red,
width:canvas.clientWidth,height:canvas.clientHeight};
}"""

DESKTOP_HEIGHTS = {1500:960, 1440:948, 1366:768, 1100:640, 1024:768, 960:640}

def check_expansion(page, width):
    toggle = page.locator("[data-field-expand]")
    canvas = page.locator(".field-state canvas").first
    dialog = page.locator("#modal")
    original = canvas.bounding_box()["width"]
    assert original >= (215 if width >= 1440 else 200 if width > 1100 else 270), original
    assert dialog.evaluate("d=>d.scrollWidth<=d.clientWidth+1")
    toggle.scroll_into_view_if_needed()
    top = dialog.evaluate("d=>d.scrollTop")
    toggle.click()
    assert toggle.inner_text() == "返回对照" and toggle.get_attribute("aria-pressed") == "true"
    assert page.locator("#cropTools").is_hidden() and page.locator(".pane").first.is_hidden()
    enlarged = canvas.bounding_box()["width"]
    assert enlarged > original * (1.5 if width > 1100 else 1), (original, enlarged)
    assert dialog.evaluate("d=>d.scrollWidth<=d.clientWidth+1 && d.scrollHeight<=d.clientHeight+1")
    assert page.locator("[data-save]").evaluate("b=>b.getBoundingClientRect().bottom<=innerHeight")
    page.keyboard.press("Escape")
    assert dialog.is_visible() and toggle.get_attribute("aria-pressed") == "false"
    assert abs(dialog.evaluate("d=>d.scrollTop")-top) <= 1
    if width in (1500,1366,1100):
        toggle.click()  # Exercise drag and resize at both scales.

def check_crop_and_return(page, uv0):
    toggle = page.locator("[data-field-expand]")
    if toggle.get_attribute("aria-pressed") == "true":
        toggle.click()
    page.evaluate("crop(0,fixture)")
    sync = page.locator("#cropTools input[type=checkbox]")
    zoom = page.locator("#cropTools input[type=range]")
    sync.check()
    zoom.evaluate("el=>{el.value='1.6';el.dispatchEvent(new Event('input'))}")
    canvas = page.locator(".field-state canvas").first
    page.evaluate("window.cropPreview=document.querySelector('#newPane canvas')")
    toggle.click()
    canvas.press("Shift+ArrowRight")
    toggle.click()
    assert sync.is_checked() and zoom.input_value() == "1.6"
    assert page.evaluate("window.cropPreview===document.querySelector('#newPane canvas')")
    for _ in range(2):
        toggle.click()
        page.keyboard.press("Escape")
        assert page.locator("#modal").is_visible() and toggle.get_attribute("aria-pressed") == "false"
    page.locator("[data-save]").click()
    after = page.evaluate("window.saved")
    assert abs(after[2]-uv0[2]-.01)<1e-6 and after[:2]+after[3:]==uv0[:2]+uv0[3:]
    page.keyboard.press("Escape")
    page.locator("#modal").wait_for(state="hidden")
    page.evaluate("cards[0].typ=2;compare(0)")
    assert page.locator("#modal > #cropTools").is_visible()
    assert not page.locator(".fieldPanel").count()

def check(page, android, state, width, out, frames):
    root = ANDROID if android else DESK
    doc = (root / ("detail.html" if android else "index.html")).read_text(encoding="utf-8")
    styles = "\n".join(re.findall(r"<style[^>]*>(.*?)</style>", doc, re.S))
    for link in re.findall(r'<link[^>]*href="([^"]+\.css)"', doc):
        if (root / link).is_file():
            styles += "\n" + (root / link).read_text(encoding="utf-8")
    if android:
        script = doc[doc.index("function maskFrom(frame)"):doc.index("let voiceArt=")]
        body = re.search(r'<dialog id="faceEditor">.*?</dialog>', doc, re.S)[0]
        field, save, entry = ".field-panel", "#saveFields", "openFace(slots[" + str(state) + "])"
    else:
        body = '<dialog id="modal"></dialog>'
        script = (DESK / "field.js").read_text(encoding="utf-8")
        for start,end in [("function compare(j)","async function restoreFace"),
                          ("function crop(j,im)","async function apply(btn)")]:
            i = doc.index(start)
            script += "\n" + doc[i:doc.index(end,i)]
        script += """
        cards[0].typ=1; urls.push(picture(),picture());
        const faceCaption=s=>s.label,esc=x=>x,nocache=picture,otherPaintings=()=>[1],ratio=()=>53/64;
        slots.forEach(s=>s.size=[848,1024]);
        """
        field, save, entry = ".fieldPanel", "[data-save]", "compare(0)"
    page.set_viewport_size({"width": width,"height": 960 if android else DESKTOP_HEIGHTS[width]})
    page.set_content(f'<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><style>{styles}</style>{body}')
    page.evaluate("f=>window.FRAMES=f", frames)
    page.add_script_tag(content=(DESK / "field-guide.js").read_text(encoding="utf-8"))
    page.add_script_tag(content=PREP + script)
    page.evaluate(entry)
    if not android:
        page.wait_for_function("!!document.querySelector('[data-save]')?.onclick")
    page.evaluate("document.getAnimations().forEach(a=>a.cancel())")
    panel = page.locator(field)
    sections = panel.locator(".field-state")
    assert sections.count() == (1 + state if android else 3), panel.inner_text()
    assert panel.evaluate("el=>el.scrollWidth<=el.clientWidth+2"), panel.bounding_box()
    panel.screenshot(path=out/f"guide-{'android' if android else 'windows'}-{width}-{state}.png")
    if not android:
        check_expansion(page, width)
    uv0 = page.evaluate("uv0")
    page.locator(save).click()
    assert page.evaluate("window.saved") == uv0
    for i in range(sections.count()):
        s=sections.nth(i)
        off=(state+i)*4
        canvas=s.locator("canvas")
        px=canvas.evaluate(PIXELS)
        assert all(47<=v<=55 for v in px["inside"][:3]) and px["blue"]>500 and px["red"]>500, px
        assert all(75 < max(c[:3]) < 160 and c[3]==255 for c in px["s"]), px
        assert abs(px["width"]/px["height"]-5/6)<.012,px
        mode=s.locator("button.field-view-mode")
        mode.click()
        assert mode.inner_text()=="返回取景框"
        result=canvas.evaluate(PIXELS)
        assert result["inside"][3]==255 and max(result["inside"][:3])<60, result
        mode.click()
        page.locator(save).click()
        assert page.evaluate("window.saved")==uv0
        canvas.scroll_into_view_if_needed()
        b=canvas.bounding_box()
        x,y=b["x"]+b["width"]*.5,b["y"]+b["height"]*.5
        page.mouse.move(x,y);page.mouse.down()
        page.mouse.move(x+b["width"]*.05,y+b["height"]*.04,steps=4);page.mouse.up()
        page.locator(save).click()
        after=page.evaluate("window.saved")
        assert .039<after[off+2]-uv0[off+2]<.07 and -.055<after[off+3]-uv0[off+3]<-.022, (after,uv0)
        assert after[:off+2]==uv0[:off+2] and after[off+4:]==uv0[off+4:]
        s.locator("input").evaluate("el=>{el.value='.42';el.dispatchEvent(new Event('input'))}")
        page.locator(save).click()
        resized=page.evaluate("window.saved")
        assert abs(resized[off]-.42)<1e-6
        dif=page.evaluate("""([a,b,i])=>{
            const f=u=>{let r=AtelierFieldGuide.crop(u,i);return [r.x+r.width/2,r.y+r.height/2]};
            return Math.max(...f(a).map((v,j)=>Math.abs(v-f(b)[j])));
        }""",[after,resized,state+i])
        assert dif<1e-6
        canvas.press("Shift+ArrowRight")
        page.locator(save).click()
        assert abs(page.evaluate("window.saved")[off+2]-resized[off+2]-.01)<1e-6
        s.get_by_text("恢复默认位置",exact=True).click()
        page.locator(save).click()
        assert page.evaluate("window.saved")==uv0
    checked = sections.count()
    if not android:
        check_crop_and_return(page, uv0)
    print("PASS", "Android" if android else "Windows", width, state, "x", checked,flush=True)

if __name__=="__main__":
    args=argparse.ArgumentParser()
    for k in ("browser","frames","out"):
        args.add_argument("--"+k,type=Path,required=True)
    a=args.parse_args()
    a.out.mkdir(parents=True,exist_ok=True)
    frames={f.stem:"data:image/png;base64,"+base64.b64encode(f.read_bytes()).decode() for f in a.frames.rglob("*field_follower_*legend.png")}
    assert len(frames)==6
    with sync_playwright() as play:
        browser=play.chromium.launch(executable_path=a.browser,headless=True,args=["--disable-background-networking"])
        for mobile, size in [(False,w) for w in DESKTOP_HEIGHTS]+([(True,390),(True,820),(True,330)] if (ANDROID / "detail.html").is_file() else []):
            for state in ([0,1] if mobile else [0]):
                page=browser.new_page()
                page.set_default_timeout(6000)
                page.route("**/*", lambda r:r.abort())
                errors=[]
                page.on("pageerror",lambda err:errors.append(str(err)))
                try:
                    check(page,mobile,state,size,a.out,frames)
                    assert not errors,errors
                finally:
                    if errors:print("page errors:",errors)
                    page.close()
        browser.close()
