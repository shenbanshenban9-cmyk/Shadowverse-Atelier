// Shared by the WebView2 and Android editors. Game UVs start at the lower left.
// Draw the *inverse* of the in-battle transform over a full, uncropped portrait.
(function (root) {
  "use strict";
  const W = 660, H = 792, pad = 12, aspect = 53 / 64;
  const shapes = [
    {box:[64,49,128,154], win:[.065,.075,.868,.86]},
    {box:[64,49,128,154], win:[.065,.075,.868,.86]},
    {box:[29,52,198,149], win:[.012,.348,.974,.594]}
  ];
  function crop(uv, state) {
    const o=4*state, [l,b,w,h]=shapes[state].win;
    const width=uv[o]*w, height=uv[o+1]*h;
    const x=uv[o+2]+uv[o]*l, y=1-uv[o+3]-uv[o+1]*(b+h);
    if (![x,y,width,height].every(Number.isFinite) || width<=0 || height<=0)
      throw Error("取景范围无效，请恢复默认位置");
    return {x,y,width,height};
  }
  function layout(r) {
    // Keep the original and the selection visible even with a wide or offset UV.
    const left=Math.min(0,r.x), top=Math.min(0,r.y);
    const bw=Math.max(1,r.x+r.width)-left, bh=Math.max(1,r.y+r.height)-top;
    const h=Math.min((W-2*pad)/(aspect*bw),(H-2*pad)/bh), w=h*aspect;
    return {x:(W-bw*w)/2-left*w,y:(H-bh*h)/2-top*h,w,h};
  }
  function resize(uv,state,value) {
    const o=4*state, [l,b,w,h]=shapes[state].win;
    const newH=uv[o+1]*value/uv[o];
    uv[o+2]-=(value-uv[o])*(l+w/2);
    uv[o+3]-=(newH-uv[o+1])*(b+h/2);
    uv[o]=value;uv[o+1]=newH;
  }
  function surface(w,h) {
    const c=document.createElement("canvas");
    c.width=w;c.height=h;
    return c.getContext("2d");
  }
  function visibleBounds(frame) {
    const sample=surface(256,256);
    sample.drawImage(frame,0,0,256,256);
    // Frame padding differs by evolution and rarity. Count only visible pixels.
    let left=256,right=0,top=256,bottom=0;
    try {
      const pixels=sample.getImageData(0,0,256,256).data;
      for(let i=0;i<65536;i++) {
        if(pixels[4*i+3]<=8) continue;
        const x=i%256,y=i>>8;
        left=Math.min(left,x);right=Math.max(right,x+1);
        top=Math.min(top,y);bottom=Math.max(bottom,y+1);
      }
    } catch { /* Preserve the entire frame if pixels can't be sampled. */ }
    return right>left ? {left,right,top,bottom} : {left:0,right:256,top:0,bottom:256};
  }
  function mount({canvas,range,uv,state,frame,mask,picture,changed}) {
    const {box:[bx,by,bw,bh]}=shapes[state], o=state*4;
    // Frame and mask resources can have different pixel densities (e.g.
    // evolved legendary masks are 512px). All game boxes use 256 units.
    const mx=(mask.naturalWidth||mask.width)/256, my=(mask.naturalHeight||mask.height)/256;
    const maskBox=[bx*mx,by*my,bw*mx,bh*my];
    const ctx=canvas.getContext("2d"), overlay=surface(W,H), result=surface(512,512);
    const toggle=document.createElement("button");
    toggle.type="button";
    toggle.className="field-view-mode";
    const section=canvas.closest("section");
    const title=section.querySelector("h4").textContent;
    const label=section.querySelector("label");
    toggle.style.cssText="display:block;width:100%;margin:8px 0 2px;padding:7px 4px;min-height:36px;font-size:13px;color:#244ed1;border:1px solid #b8c9ef;background:#fff;border-radius:10px";
    section.insertBefore(toggle,label||range);
    canvas.width=W;canvas.height=H;
    canvas.tabIndex=0;
    canvas.style.cssText="display:block;aspect-ratio:5/6;height:auto;max-width:none;touch-action:none;cursor:grab;border-radius:10px;background-color:#dce4f1;background-image:conic-gradient(#edf1f8 25%,transparent 0 50%,#edf1f8 0 75%,transparent 0);background-size:20px 20px";
    range.setAttribute("aria-label",title+"取景范围");
    let effect=false, drag=null, view, redrawId=0;
    // Include the visible decorations outside the artwork aperture. The
    // source rectangle and these frame coordinates use the SAME UV transform.
    const extents=visibleBounds(frame);
    function decorated(r) {
      const sx=r.width/bw,sy=r.height/bh;
      return {x:r.x+(extents.left-bx)*sx,y:r.y+(extents.top-by)*sy,
              width:(extents.right-extents.left)*sx,height:(extents.bottom-extents.top)*sy};
    }
    function paintGuide(src,r) {
      const v=view=drag?.view || layout(decorated(r));
      const x=v.x+r.x*v.w,y=v.y+r.y*v.h,w=r.width*v.w,h=r.height*v.h;
      ctx.drawImage(src,v.x,v.y,v.w,v.h);
      overlay.clearRect(0,0,W,H);
      overlay.fillStyle="rgba(0,0,0,.54)";
      overlay.fillRect(v.x,v.y,v.w,v.h);
      overlay.globalCompositeOperation="destination-out";
      overlay.drawImage(mask,...maskBox,x,y,w,h);
      overlay.globalCompositeOperation="source-over";
      ctx.drawImage(overlay.canvas,0,0);
      // Keep the original game frame, including its attack/defence badges,
      // over the edited image. Only the picture outside its aperture is dim.
      ctx.drawImage(frame,x-bx*w/bw,y-by*h/bh,256*w/bw,256*h/bh);
    }
    function paintResult(src,r) {
      result.clearRect(0,0,512,512);
      const w=src.naturalWidth||src.width,h=src.naturalHeight||src.height;
      result.drawImage(src,r.x*w,r.y*h,r.width*w,r.height*h,2*bx,2*by,2*bw,2*bh);
      result.globalCompositeOperation="destination-in";result.drawImage(mask,0,0,512,512);
      result.globalCompositeOperation="source-over";result.drawImage(frame,0,0,512,512);
      ctx.drawImage(result.canvas,0,(H-W)/2,W,W);
    }
    function draw() {
      if(redrawId) {cancelAnimationFrame(redrawId);redrawId=0;}
      const src=picture(),r=crop(uv,state);
      ctx.clearRect(0,0,W,H);
      if(effect) paintResult(src,r); else paintGuide(src,r);
      range.min=Math.min(.1,uv[o]);range.max=Math.max(1.5,uv[o]);range.value=uv[o];
    }
    function schedule() {
      if(!redrawId)redrawId=requestAnimationFrame(draw);
    }
    function mode() {
      toggle.textContent=effect?"返回取景框":"查看战场效果";
      toggle.setAttribute("aria-pressed",String(effect));
      canvas.setAttribute("aria-label",title+(effect?"战场效果，拖动卡图":"取景，拖动亮区调整位置"));
      toggle.title=title+" · "+toggle.textContent;
      draw();
    }
    function stop(e) {
      if(!drag || drag.id!==e.pointerId)return;
      drag=null;canvas.style.cursor="grab";draw();
    }
    toggle.onclick=()=>{drag=null;effect=!effect;mode();};
    range.oninput=()=>{
      const value=Number(range.value);
      if (!Number.isFinite(value)||value<=0)return;
      resize(uv,state,value); changed(); schedule();
    };
    canvas.onpointerdown=e=>{
      if(drag||e.button!==0||!e.isPrimary)return;
      canvas.setPointerCapture(e.pointerId);
      const rect=canvas.getBoundingClientRect(),r=crop(uv,state);
      const dx=effect?-r.width*256/(W*bw):1/view.w;
      const dy=effect?-r.height*256/(W*bh):1/view.h;
      drag={id:e.pointerId,x:e.clientX,y:e.clientY,u:uv[o+2],v:uv[o+3],
            xScale:dx*W/rect.width,yScale:dy*H/rect.height,view};
      canvas.style.cursor="grabbing";
    };
    canvas.onpointermove=e=>{
      if(!drag||drag.id!==e.pointerId)return;
      const u=drag.u+(e.clientX-drag.x)*drag.xScale;
      const v=drag.v-(e.clientY-drag.y)*drag.yScale;
      if(u===uv[o+2]&&v===uv[o+3])return;
      uv[o+2]=u;uv[o+3]=v;
      changed();schedule();
    };
    canvas.onpointerup=canvas.onpointercancel=canvas.onlostpointercapture=stop;
    canvas.onkeydown=e=>{
      const dirs={ArrowRight:[1,0],ArrowLeft:[-1,0],ArrowUp:[0,1],ArrowDown:[0,-1]};
      if(!Object.prototype.hasOwnProperty.call(dirs,e.key))return;
      e.preventDefault();
      const [x,y]=dirs[e.key], step=(effect?-1:1)*(e.shiftKey ? .01 : .001);
      uv[o+2]+=x*step;uv[o+3]+=y*step;changed();draw();
    };
    mode();
    return draw;
  }
  root.AtelierFieldGuide={mount,crop,layout,resize};
})(globalThis);
