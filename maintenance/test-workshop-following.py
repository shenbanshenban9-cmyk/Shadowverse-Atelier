"""Shared WebView regression for following, private people lists and page jumps.

Both native bridges are simulated. All traffic is blocked, including images.
"""
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

APP = Path(__file__).resolve().parents[1] / "desktop_app"
MOBILE = APP.parents[1] / "shared"
if not (MOBILE / "leaders.js").is_file():
    MOBILE = APP


STUB = """
const account={username:'sample',nickname:'测试用户'};
const own='a'.repeat(32);
const ids=Array.from({length:13},(_,i)=>(i+1).toString(16).padStart(32,'0'));
const selected=new Set(ids);
const requests=[];
let fail='',legacy=false,finish,hold=false;
function member(id){
  return {authorId:id,nickname:'作者 '+(ids.indexOf(id)+1),signature:'<b>文字</b> 测试'.repeat(6),
    avatar:'',isFollowing:selected.has(id)};
}
function profile(id){
  const mine=id===own;
  const p={authorId:id,own:mine,nickname:mine?account.nickname:member(id).nickname,avatar:'',
    signature:'签名',works:0,hearts:0,downloads:0};
  if(!legacy)Object.assign(p,{canFollow:!mine,isFollowing:selected.has(id),
    following:mine?selected.size:2,followers:mine?1:Number(selected.has(id))});
  return {profile:p};
}
async function rpc(action,p){
  requests.push({action,...p});
  if(action==='account'){
    if(p.op==='profile')return profile(p.authorId||own);
    if(p.op==='relations'){
      if(fail==='expired')return {error:'登录已过期，请重新登录'};
      const rows=p.kind==='followers'?[ids[12]]:[...selected];
      const start=(Number(p.page)-1)*12;
      return {items:rows.slice(start,start+12).map(member),total:rows.length,page:+p.page,pageSize:12};
    }
    if(p.op==='follow'){
      if(hold)await new Promise(r=>finish=r);
      if(fail==='follow')return {error:'请稍后再试'};
      if(p.state==='1')selected.add(p.authorId);
      if(p.state==='0')selected.delete(p.authorId);
      return profile(p.authorId);
    }
    return {account,deviceHearts:0,deviceWorks:0};
  }
  if(action==='info')return {server:'cn',platform:mobile?'android':'pc'};
  if(action==='list'){
    const id=p.authorId||ids[12];
    const items=p.authorId===own||(!legacy&&p.following&&!selected.has(id))?[]:[{
      id:'b'.repeat(32),authorId:id,author:member(id).nickname,status:'approved',tags:[],
      title:'第 '+p.page+' 页作品',cardName:'测试卡牌',cardId:'12345678',platform:'pc',server:'cn'}];
    return {account,items,total:items.length?53:0,moderation:1,selfAvatar:'',
      ...(!legacy&&p.following?{following:true}:{})};
  }
  return {items:[]};
}
if(mobile){
  window.mobileMods={};
  window.Atelier={async workshop(id,a,p){cardWorkshop.reply(id,await rpc(a,JSON.parse(p))) }};
}else window.pywebview={api:{workshop:rpc}};
const rows=Array.from({length:97},(_,i)=>({key:String(i),cardId:String(i),cardName:'牌 '+i,tags:[],
  metadata:{},cover:'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=='}));
cardWorkshop.open(async()=>rows,()=>{},{catalog:async()=>[]});
"""


def check(browser, width):
    mobile = width < 900
    source = MOBILE if mobile else APP
    page = browser.new_page(viewport={"width":width,"height":840},offline=True,
                            is_mobile=mobile,has_touch=mobile,reduced_motion="reduce")
    errors = []
    page.on("pageerror",lambda e:errors.append(str(e)))
    page.set_default_timeout(4000)
    page.route("**/*",lambda r:r.abort())
    page.route("**/workshop.css",lambda r:r.fulfill(path=source/"workshop.css"))
    page.set_content('<meta name="viewport" content="width=device-width,initial-scale=1">'
                     '<base href="https://workshop.invalid/"><link rel="stylesheet" href="workshop.css">')
    page.add_script_tag(path=source/"workshop.js")
    page.evaluate(f"window.mobile={int(mobile)}")
    page.add_script_tag(content=STUB)
    q = page.locator
    fits = lambda: q(".shell").evaluate("el=>el.scrollWidth<=el.clientWidth+1")
    back = lambda: page.evaluate("cardWorkshop.back()")

    def jump(n, enter=True, last=False):
        el = q(".page-jump").last if last else q(".page-jump").first
        field = el.locator("input")
        expect(field).to_have_attribute("inputmode","numeric")
        field.fill(n)
        if enter:
            field.press("Enter")
        else:
            el.locator("button").click()

    q(".notice-accept").click()
    q("[data-tab=following]").click()
    expect(q(".page-position")).to_have_text("1 / 3")
    assert fits()
    for value in ("", "0", "3.5", "-1", "4", "2e0"):
        jump(value)
        expect(q(".page-error")).to_contain_text("1 到 3")
    field = q(".page-jump input")
    field.fill("3")
    field.evaluate("""el=>{for(const extra of [{isComposing:true},{keyCode:229}])
      el.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',...extra}))}""")
    expect(q(".page-position")).to_have_text("1 / 3")
    jump("２")
    expect(q(".page-position")).to_have_text("2 / 3")
    assert page.evaluate("requests.filter(p=>p.following===true&&p.action==='list').length===2")
    q(".author-link").click()
    expect(q(".social-counts button")).to_have_count(0)
    expect(q(".social-counts")).to_contain_text("1 粉丝")
    expect(q(".follow-toggle")).to_have_text("取消关注")
    page.evaluate("fail='follow'")
    q(".follow-toggle").click()
    expect(q(".follow-error")).to_contain_text("请稍后")
    expect(q(".follow-toggle")).to_be_enabled()
    page.evaluate("fail='';hold=true")
    q(".follow-toggle").evaluate("el=>{el.click();el.click()}")
    expect(q(".follow-toggle")).to_be_disabled()
    assert page.evaluate("requests.filter(p=>p.op==='follow').length===2")
    back()
    page.evaluate("hold=false;finish()")
    expect(q(".work-list")).to_contain_text("暂无已关注")
    expect(q(".follow-toggle")).to_have_count(0)
    q(".discover").click()
    q(".author-link").click()
    expect(q(".social-counts")).to_contain_text("0 粉丝")
    q(".follow-toggle").click()
    expect(q(".social-counts")).to_contain_text("1 粉丝")
    back()
    q(".account-entry").click()
    expect(q("[data-relations=following]")).to_contain_text("13")
    expect(q(".follow-toggle")).to_have_count(0)
    q("[data-relations=following]").click()
    expect(q(".person")).to_have_count(12)
    assert fits()
    expect(q(".person-open small b")).to_have_count(0)
    jump("2",False)
    expect(q(".page-position")).to_have_text("2 / 2")
    q(".person-open").click()
    expect(q(".profile-copy h1")).to_have_text("作者 13")
    q(".author-back").click()
    expect(q(".page-position")).to_have_text("2 / 2")
    q(".person .follow-toggle").click()
    expect(q(".person")).to_have_count(12)
    expect(q(".people-total")).to_have_text("12 人")
    expect(q(".pages")).to_have_count(0)
    q("[data-people=followers]").click()
    expect(q(".person .follow-toggle")).to_have_text("关注")
    q(".person .follow-toggle").click()
    expect(q(".person .follow-toggle")).to_have_text("取消关注")
    q(".refresh").click()
    expect(q(".person")).to_have_count(1)
    back()
    expect(q("[data-relations=following]")).to_contain_text("13")
    assert page.evaluate("""requests.filter(p=>p.op==='relations').every(p=>!p.authorId&&
        typeof p.page==='string'&&['following','followers'].includes(p.kind))""")
    assert page.evaluate("""requests.filter(p=>p.following).every(p=>
        !p.authorId&&!p.favorites&&!p.mine&&p.following===true)""")
    back()
    q(".publish").click()
    q(".multi").click()
    q("[data-choice='0']").click()
    jump("３",False,True)
    expect(q(".choice")).to_have_count(1)
    assert fits()
    q("[data-choice='96']").click()
    jump("1")
    expect(q("[data-choice='0']")).to_have_attribute("aria-pressed","true")
    expect(q(".prepare")).to_be_enabled()
    back()
    page.evaluate("legacy=true")
    q("[data-tab=following]").click()
    expect(q(".problem")).to_contain_text("暂不支持")
    expect(q(".tile")).to_have_count(0)
    q("[data-tab=all]").click()
    q(".author-link").click()
    expect(q(".profile-copy h1")).to_have_text("作者 13")
    expect(q(".social-counts,.follow-toggle")).to_have_count(0)
    back()
    page.evaluate("legacy=false;fail='expired'")
    q(".account-entry").click()
    q("[data-relations=followers]").click()
    expect(q(".account-message")).to_contain_text("登录已过期")
    expect(q(".person,.social-counts,.follow-toggle")).to_have_count(0)
    assert not errors,errors
    page.close()
    print("Following and page jumps OK",width,flush=True)


if __name__ == "__main__":
    with sync_playwright() as p:
        browser = p.chromium.launch(channel="chrome",headless=True)
        for width in (1440,390,768,320):
            check(browser,width)
        browser.close()
