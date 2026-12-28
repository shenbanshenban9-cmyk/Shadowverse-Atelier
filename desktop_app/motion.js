// Keep navigation synchronous. Only animate the pieces that changed, never the scrolling root.
(()=>{
  const surface=document.querySelector('body>main');
  if(!surface||!surface.animate)return;
  const reduced=matchMedia('(prefers-reduced-motion: reduce)');
  const playing=new Map();
  const ease='cubic-bezier(.2,.82,.24,1)';
  const depths={home:0,library:1,stages:1,'leader-list':1,'home-catalog':1,mods:1,
    edit:2,stage:2,'leader-edit':2,'home-editor':2,'mod-inbox':2};
  let route=null, source=null, lastCard=null, grid=null;
  function play(node,frames,duration=340,delay=0){
    if(!node||reduced.matches||!node.isConnected||document.hidden)return;
    playing.get(node)?.cancel();
    const anim=node.animate(frames,{duration,delay,easing:ease,fill:'backwards'});
    playing.set(node,anim);
    anim.onfinish=anim.oncancel=()=>{if(playing.get(node)===anim)playing.delete(node)};
  }
  function stop(){
    for(const a of playing.values())a.cancel();
    playing.clear();
    source=null;
  }
  reduced.addEventListener?.('change',stop);
  function reveal(node,x,y,delay=0){
    play(node,[{opacity:.32,transform:'translate('+x+'px,'+y+'px)'},{opacity:1,transform:'none'}],330,delay);
  }
  function cascade(container,max=8,dx=0){
    if(!container||reduced.matches)return;
    let i=0;
    for(const child of container.children){
      if(i>=max)break;
      if(child.hidden)continue;
      play(child,[{opacity:.45,transform:'translate('+dx+'px,10px) scale(.985)'},
        {opacity:1,transform:'none'}],350,i++*18);
    }
  }
  // The two rectangles are viewport coordinates, before and after the existing scroll restoration.
  function expand(card,from){
    if(!card||!from||from.id!==String(idx)||performance.now()-from.at>1200)return false;
    const a=from.rect,b=card.getBoundingClientRect();
    if(!a.width||!b.width||a.bottom<0||a.top>innerHeight||b.top>innerHeight)return false;
    const x=a.left-b.left+(a.width-b.width)/2,y=a.top-b.top+(a.height-b.height)/2;
    const scale=Math.max(.38,Math.min(1,a.width/b.width,a.height/b.height));
    play(card,[{opacity:.6,transform:'translate('+x+'px,'+y+'px) scale('+scale+')'},
      {opacity:1,transform:'translate(0,-1px) scale(1.004)',offset:.82},
      {opacity:1,transform:'none'}],410);
    return true;
  }
  const gridObserver=new MutationObserver(()=>{
    if(!grid?.isConnected||reduced.matches)return;
    if(document.activeElement?.matches('input[type=search],input[type=text],#q'))return;
    cascade(grid);
  });
  function transition(){
    const next=typeof view==='string'?view:'';
    if(!next||route===next)return;
    const from=source,previous=route;
    stop();
    route=next;
    gridObserver.disconnect();
    grid=surface.querySelector('.grid,.stage-grid,.home-catalog-grid,.ld-grid');
    if(grid)gridObserver.observe(grid,{childList:true});
    if(reduced.matches)return;
    const back=depths[next]<depths[previous];
    const dx=previous?(back?-14:20):0;
    const get=s=>surface.querySelector(s);
    if(next==='home'){
      cascade(get('.hero-copy'),4,dx);
      cascade(get('.home.atlas'),4);
      play(get('#leaderHero'),[{opacity:.32},{opacity:1}],440);
    }else if(next==='edit'){
      const face=get('.face-unit');
      lastCard=previous==='library'?String(idx):null;
      const lifted=expand(face,from);
      if(!lifted)reveal(face,dx,8,15);
      reveal(get('.face-unit+.face-unit'),dx,10,48);
      reveal(get('.card-title'),lifted?0:dx,4);
      reveal(get('.slots'),0,10,55);
    }else if(next==='mods'){
      if(get('.ms-resumed'))return;
      reveal(get('.ms-head'),dx,5);
      reveal(get('.ms-nav'),0,7,22);
      reveal(get('.ms-hero'),0,10,40);
    }else{
      reveal(get('h1,.stage-title,.ld-heading,.ms-mailhead'),dx,5);
      reveal(get('.filter-sidebar'),dx,7,12);
      cascade(get('.ld-layout,.home-previews'),3,dx);
      if(previous==='edit'&&next==='library'&&lastCard!==null){
        const node=get('[data-card-index="'+lastCard+'"]');
        play(node,[{transform:'scale(.965)',boxShadow:'0 0 0 3px #345dff45'},
          {transform:'none',boxShadow:'0 0 0 7px #345dff00'}],385);
        lastCard=null;
      }else if(!back)cascade(grid,8,dx/2);
    }
  }
  surface.addEventListener('click',event=>{
    if(reduced.matches)return;
    const btn=event.target.closest('button');
    if(!btn||btn.disabled)return;
    if(btn.matches('.grid .card[data-card-index]')){
      source={at:performance.now(),id:btn.dataset.cardIndex,rect:btn.getBoundingClientRect()};
    }else if(btn.matches('.ld-toolbar button,.ms-switch button')){
      const bar=btn.parentElement,old=bar.querySelector('[aria-pressed=true],[aria-selected=true]');
      if(old===btn)return;
      const dir=old?Math.sign(btn.offsetLeft-old.offsetLeft):1;
      requestAnimationFrame(()=>{
        if(!bar.isConnected)return;
        if(bar.matches('.ld-toolbar')){
          reveal(surface.querySelector('.ld-stage'),dir*12,0);
        }else{
          reveal(surface.querySelector('.ms-track'),dir*12,0);
        }
      });
    }
  },true);
  new MutationObserver(()=>{
    // The background editor replaces its own loading placeholder once textures arrive.
    if(route==='stage'&&view==='stage')cascade(surface.querySelector('.stage-work'),3,10);
    else transition();
  }).observe(surface,{childList:true});
  transition();
})();
