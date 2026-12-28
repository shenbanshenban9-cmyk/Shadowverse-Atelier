"""Offline login and notice timing regression. Run with Python Playwright and Chrome installed."""
import os
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]
DESKTOP = ROOT / "desktop_app"
# Match build.ps1. Its copied shared JS/CSS supersede the mobile asset drafts.
mobile_repo = os.environ.get("ATELIER_ANDROID_REPO")
ANDROID = Path(mobile_repo).resolve() / "shared" if mobile_repo else None

# Drive each list response explicitly. No real account, game files or network.
MOCK = """
const account={username:'test_user',nickname:'测试'};
let replyList, seen=[], frames=0, loginIds=[], resetRequests=[];
function rpc(action,params) {
  if(action==='account'){
    if(params.op==='login')loginIds.push(params.username);
    if(params.op==='profile')return {profile:{
      authorId:'c'.repeat(32),nickname:account.nickname,signature:'测试签名',
      avatar:'',own:true,works:0,hearts:0,downloads:0
    }};
    if(['sendResetCode','checkResetCode','resetPassword'].includes(params.op)){
      resetRequests.push({...params});
      if(params.op==='sendResetCode')return {sent:true,retryAfter:60};
      if(params.op==='checkResetCode')return {verified:params.emailCode==='012345'};
      return {account};
    }
    if(params.op==='captcha')return {
      captchaId:'a'.repeat(32),captchaImage:document.createElement('canvas').toDataURL()
    };
    return {account:params.op==='status'&&!cached?null:account};
  }
  if(action==='info')return {server:'cn',platform:mobile?'android':'pc'};
  if(action==='list')return new Promise(resolve=>replyList=resolve);
  return {items:[]};
}
if(mobile){
  window.mobileMods={};
  window.Atelier={async workshop(id,action,json){
    cardWorkshop.reply(id,await rpc(action,JSON.parse(json)));
  }};
}else window.pywebview={api:{workshop:rpc}};
function frame(){
  const ui=document.querySelector('#card-workshop>div')?.shadowRoot;
  if(ui?.querySelector('.work-list .empty')&&!ui.querySelector('.workshop-notice'))frames++;
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
const openModal=HTMLDialogElement.prototype.showModal;
HTMLDialogElement.prototype.showModal=function(){
  if(this.matches('.workshop-notice')){
    const shell=this.getRootNode().querySelector('.shell');
    // Hover styles on individual buttons may still be transitioning.
    const entering=shell.getAnimations({subtree:true}).some(a=>
      a.effect.target.matches('.heading,.tools,.strip')&&a.playState==='running');
    seen.push(frames>0&&shell.clientHeight>0&&shell.dataset.page==='list'&&!entering);
  }
  openModal.call(this);
};
function start(){frames=0;cardWorkshop.open(async()=>[],()=>{},{});}
function reply(result={account,items:[],total:0,moderation:1}){
  const send=replyList;replyList=null;send(result);
}
start();
"""


def check(browser, mobile, reduced):
    source = ANDROID if mobile else DESKTOP
    page = browser.new_page(
        viewport=dict(width=390 if mobile else 1400, height=820),
        has_touch=mobile, is_mobile=mobile, offline=True,
        reduced_motion="reduce" if reduced else "no-preference",
    )
    page.set_default_timeout(3500)
    errors = []
    page.on("pageerror", lambda exc: errors.append(str(exc)))
    page.route("**/*", lambda route: route.abort())
    page.route("**/workshop.css", lambda route: route.fulfill(path=source / "workshop.css"))
    page.set_content('<meta name="viewport" content="width=device-width,initial-scale=1">'
                     '<base href="https://workshop.invalid/"><link rel="stylesheet" href="workshop.css">')
    page.add_script_tag(path=source / "workshop.js")
    page.evaluate(f"window.mobile={int(mobile)};window.cached={int(reduced)}")
    page.add_script_tag(content=MOCK)
    find = page.locator
    notice = find(".workshop-notice")

    def pending():
        page.wait_for_function("!!replyList")
        expect(notice).to_have_count(0)

    identifier = find("[name=username]")
    submit = find(".account-box [type=submit]")

    def login(value):
        expect(find("#account-title")).to_have_text("登录工坊账号")
        expect(notice).to_have_count(0)
        expect(identifier).to_have_attribute("placeholder", "请输入用户名或邮箱")
        expect(identifier).to_have_attribute("autocomplete", "username")
        expect(find("[name=password]")).to_have_attribute("autocomplete", "current-password")
        identifier.fill(value)
        find("[name=password]").fill("Sample1234")
        submit.click()

    if not reduced:
        find("[data-account=register]").click()
        expect(find("[name=email]")).to_have_attribute("placeholder", "请填写正确的邮箱地址")
        expect(find(".captcha img")).to_be_visible()
        identifier.fill("name@example.org")
        submit.click()
        expect(identifier).to_have_attribute("aria-invalid", "true")
        find("[data-account=back]").click()
        for bad in ("bad@@example.org", "test@host", "a" * 65 + "@example.org"):
            login(bad)
            expect(identifier).to_have_attribute("aria-invalid", "true")
        assert page.evaluate("loginIds") == []
        login("test_user")
    pending()
    assert page.evaluate("loginIds") == ([] if reduced else ["test_user"])
    page.evaluate("reply({error:'登录已过期，请重新登录'})")
    address = "Example.Name+artwork@Mail.Example.org"
    login(f"  {address}  ")
    pending()
    assert page.evaluate("loginIds.at(-1)") == address
    page.evaluate("reply({error:'网络连接失败'})")
    expect(find(".retry")).to_be_visible()
    expect(notice).to_have_count(0)
    find(".retry").click()
    pending()
    page.evaluate("reply()")
    expect(notice).to_be_visible()
    assert page.evaluate("seen") == [True]
    find(".notice-accept").click()
    find(".refresh").click()
    pending()
    page.evaluate("reply()")
    expect(find(".work-list .empty")).to_be_visible()
    page.evaluate("""async()=>{
      const finite=document.getAnimations().filter(a=>isFinite(a.effect.getTiming().iterations));
      await Promise.allSettled(finite.map(a=>a.finished));
      await new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done)));
    }""")
    assert page.evaluate("seen") == [True]
    find(".account-entry").click()
    pending()
    page.evaluate("reply()")
    expect(find(".profile-copy h1")).to_have_text("测试")
    expect(find(".profile-copy p")).to_have_text("测试签名")
    find(".author-back").click()
    pending()
    page.evaluate("reply()")
    expect(find(".work-list .empty")).to_be_visible()
    assert page.evaluate("seen") == [True]
    find(".back").click()
    expect(find("#card-workshop")).to_have_count(0)
    page.evaluate("cached=1;start()")
    pending()
    page.evaluate("cardWorkshop.back();reply()")
    expect(find("#card-workshop")).to_have_count(0)
    page.evaluate("start()")
    pending()
    page.evaluate("reply()")
    expect(notice).to_be_visible()
    assert page.evaluate("seen") == [True, True]
    if mobile:
        page.evaluate("cardWorkshop.back()")
    else:
        find(".notice-exit").click()
    expect(find("#card-workshop")).to_have_count(0)

    # Check the actual request payloads at the native bridge, without sending mail.
    page.evaluate("cached=0;start()")
    find("[data-account=checkResetCode]").click()
    expect(find("[name=email]")).to_have_attribute("placeholder", "请填写正确的邮箱地址")
    expect(find(".captcha img")).to_be_visible()
    expect(find("[name=newPassword]")).to_have_count(0)
    expect(find("[data-account=recover]")).to_have_count(0)
    find("[name=email]").fill(address)
    find("[name=captchaCode]").fill("AC3K6")
    find("[data-account=sendCode]").click()
    expect(find("[data-account=sendCode]")).to_be_disabled()
    find("[name=emailCode]").fill("123456")
    submit.click()
    expect(find(".account-message")).to_contain_text("验证码")
    expect(find("[name=newPassword]")).to_have_count(0)
    find("[name=emailCode]").fill("012345")
    submit.click()
    expect(find("#account-title")).to_have_text("设置新密码")
    expect(find("[name=emailCode]")).to_have_count(0)
    expect(find("[name=newPassword]")).to_have_attribute("autocomplete", "new-password")
    password = "Offline-only+123"
    find("[name=newPassword]").fill(password)
    find("[name=confirm]").fill("mismatch")
    submit.click()
    expect(find("[name=confirm]")).to_have_attribute("aria-invalid", "true")
    find("[name=confirm]").fill(password)
    submit.click()
    expect(find(".account-box")).to_have_count(0)
    assert page.evaluate("resetRequests") == [
        dict(op="sendResetCode", email=address, captchaId="a" * 32, captchaCode="AC3K6"),
        dict(op="checkResetCode", email=address, emailCode="123456"),
        dict(op="checkResetCode", email=address, emailCode="012345"),
        dict(op="resetPassword", email=address, emailCode="012345", newPassword=password),
    ]
    expect(notice).to_have_count(0)
    pending()
    page.evaluate("reply()")
    expect(notice).to_be_visible()
    assert page.evaluate("seen") == [True, True, True]
    find(".notice-exit").click()
    expect(find("#card-workshop")).to_have_count(0)
    page.evaluate("cached=0;start()")
    find("[data-account=register]").click()
    identifier.fill("new_user")
    find("[name=nickname]").fill("测试")
    find("[name=email]").fill(address)
    find("[name=emailCode]").fill("012345")
    find("[name=password]").fill(password)
    find("[name=confirm]").fill(password)
    # The offline registration fixture requires both explicit consents since 1.3.1.
    for selector in ("#policy-agree", "#overseas-agree"):
        expect(find(selector)).not_to_be_checked()
        find(selector).check()
    submit.click()
    pending()
    expect(find(".account-box")).to_have_count(0)
    page.evaluate("reply()")
    expect(notice).to_be_visible()
    find(".notice-exit").click()
    assert not errors, errors
    page.close()
    print(f"Passed {'Android' if mobile else 'desktop'} {source} with reduced motion = {reduced}")


def check_desktop_tiles(browser):
    page = browser.new_page(viewport={"width": 1750, "height": 950}, offline=True, reduced_motion="reduce")
    page.set_default_timeout(4500)
    page.route("**/*", lambda r: r.abort())
    page.route("**/workshop.css", lambda r: r.fulfill(path=DESKTOP / "workshop.css"))
    page.set_content('<base href="https://workshop.invalid/">')
    page.add_script_tag(path=DESKTOP / "workshop.js")
    page.add_script_tag(content="""
      let hits=[],batches=[],revision=1,scans=0;
      const canvas=document.createElement('canvas');
      const avatar=canvas.toDataURL('image/jpeg'),cover=canvas.toDataURL('image/webp');
      const account={username:'test_user',nickname:'测试'};
      function rpc(action,params){
        hits.push(action);
        if(action==='account'&&params.op==='status'){
          let count=0;
          const items=Array.from({length:4},(_,i)=>{
            const thumbHash=String(i===0?revision:i+3).repeat(64);
            const row={id:String(i).repeat(32),title:'卡牌',cardName:'测试',cardId:'1000000'+i,
              author:'作者',platform:'pc',server:'cn',preview:true,variants:['before'],
              status:'approved',tags:[],revision,thumbHash};
            if(!params.firstPage.tiles.includes(thumbHash)){row.thumbUrl=cover;count++}
            return row;
          });
          batches.push(count);
          return {account,firstPage:{items,account,total:4,moderation:1,selfAvatar:avatar}};
        }
        if(action==='display')return new Promise(()=>{});
        if(action==='info')return {platform:'pc',server:'cn'};
        return {items:[]};
      }
      window.pywebview={api:{workshop:rpc}};
    """)
    for revision in (1, 1, 2):
        page.evaluate(f"revision={revision};cardWorkshop.open(async()=>{{scans++;return []}},()=>{{}},{{}})")
        expect(page.locator(".workshop-notice")).to_be_visible()
        expect(page.locator(".account-entry img")).to_have_count(1)
        expect(page.locator(".tile .image img")).to_have_count(4)
        page.wait_for_function("""()=>[...document.querySelector('#card-workshop>div').shadowRoot
            .querySelectorAll('.tile .image img,.account-entry img')].every(img=>img.naturalWidth>0)""")
        page.locator(".notice-exit").click()
        expect(page.locator("#card-workshop")).to_have_count(0)
    assert page.evaluate("batches") == [4, 0, 1]
    assert page.evaluate("scans") == 0
    assert page.evaluate("hits.filter(x=>x==='account').length===3&&!hits.includes('list')&&!hits.includes('preview')")
    page.close()
    print("Desktop: 4 / 0 / 1 covers, even with delayed originals")


if __name__ == "__main__":
    with sync_playwright() as playwright:
        chrome = os.environ.get("CHROME_BIN")
        options = {"executable_path": chrome} if chrome else {"channel": "chrome"}
        browser = playwright.chromium.launch(headless=True, **options)
        if ANDROID is None:
            print("SKIP Android layouts (set ATELIER_ANDROID_REPO to enable)")
        for is_mobile in ((False, True) if ANDROID else (False,)):
            for reduce_motion in (False, True):
                check(browser, is_mobile, reduce_motion)
        check_desktop_tiles(browser)
        browser.close()
