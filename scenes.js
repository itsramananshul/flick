(()=>{
const one=(s,root=document)=>root.querySelector(s),all=(s,root=document)=>[...root.querySelectorAll(s)]
const scenes=all('.scene'),active=new Set(),timers=new Map()
let frozen=false
document.body.classList.add('enhanced')
const observer=new IntersectionObserver(entries=>{
 for(const e of entries){
 const section=e.target
 section.classList.toggle('live',e.isIntersecting)
 if(e.isIntersecting)active.add(section)
 else active.delete(section)
 }
})
for(const scene of scenes)observer.observe(scene)
function later(scene,ms,fn,key=scene){
 timers.set(key,{scene,ms,fn})
}
let last=performance.now()
setInterval(()=>{
 const now=performance.now(),delta=Math.min(100,now-last);last=now
 if(frozen||document.hidden||reduced.matches)return
 for(const [key,job] of timers){
 if(active.has(job.scene)&&(job.ms-=delta)<=0){timers.delete(key);job.fn()}
 }
},50)
function choose(selector,callback,initial=0){
 const buttons=all(selector+' button')
 function select(i,manual=false){
 buttons.forEach((b,n)=>b.setAttribute('aria-pressed',i===n))
 callback(i,buttons[i],manual)
 }
 buttons.forEach((b,i)=>b.addEventListener('click',()=>select(i,true)))
 if(initial>=0)select(initial)
 return select
}
function replay(el){
 for(const anim of el.getAnimations({subtree:true})){anim.currentTime=0}
}
for(const wave of all('.voice')){
 for(let i=0;i<14;i++){
 const bar=document.createElement('i')
 bar.style.setProperty('--h',4+19*Math.sin(i*2.4)**2+'px')
 bar.style.setProperty('--lag',-i*.09+'s')
 wave.append(bar)
 }
}
function speak(scene,text,after){
 const label=one('.island span',scene)
 scene.classList.add('talking');label.textContent=text
 const finish=()=>{scene.classList.remove('talking');if(after)label.textContent=after}
 if(reduced.matches)finish()
 else later(scene,1900,finish,label)
}
const mark=choose('.marks',(i,b)=>one('#providers output').textContent=b.dataset.tip)
all('.marks button').forEach((b,i)=>{b.onpointerenter=()=>mark(i);b.onfocus=()=>mark(i)})
const how=$('how'),mobile=matchMedia('(max-width:760px)')
const step=choose('#how .seg',(i,b,manual)=>{
 how.dataset.step=i
 one('h2',how).textContent=['Say what you need.','Flick finds the fields.','It clicks and types.','It checks the result.'][i]
 speak(how,['Fill in Sam and Rome','Looking for Name and City','Adding Sam to your contacts','Done · Sam, Rome'][i])
 timers.delete(how)
 if(!manual&&mobile.matches&&i<3)later(how,2600,()=>step(i+1))
},reduced.matches?3:0)
let scrollStep=-1
function track(){
 if(frozen||reduced.matches||mobile.matches)return
 const r=how.getBoundingClientRect()
 if(r.bottom<0||r.top>innerHeight)return
 const i=Math.max(0,Math.min(3,Math.floor((innerHeight*.24-r.top)/Math.max(1,r.height-innerHeight)*4)))
 if(scrollStep!==i){scrollStep=i;step(i)}
}
addEventListener('scroll',track,{passive:true})
track()
const states=$('states')
const pose=choose('.modes',(i,b,manual)=>{
 const [turn,yaw,size]=[[-8,0,.9],[8,-18,1],[26,25,.87],[-16,34,1],[0,-42,.78],[-4,5,1.09]][i]
 for(const [k,v] of Object.entries({turn:turn+'deg',yaw:yaw+'deg',size}))states.style.setProperty('--'+k,v)
 speak(states,['Ask Flick','Listening','Working · Write a note','Waiting for you','Paused · Say “go on”','Done · Note written'][i])
 timers.delete(states)
 if(!manual)later(states,2850,()=>pose((i+1)%6))
},-1)
pose(reduced.matches?5:0)
const interrupt=$('interrupt'),envelope=one('.envelope'),job=one('.job')
choose('.speech',(i,b)=>{
 speak(interrupt,b.textContent,['20 guests','Title added','Mail','Stopped','Working'][i])
 timers.delete(interrupt)
 interrupt.classList.toggle('held',i===3)
 envelope.hidden=true
 if(i===0)one('.guests strong').textContent='20'
 if(i===1)$('occasion').textContent='Friday dinner'
 job.textContent=['Guest count updated','Title added','Next · Open Mail','Stopped','Filling in the guest list…'][i]
 if(i===2){
 const open=()=>{envelope.hidden=false;job.textContent='Mail opened'}
 if(reduced.matches)open();else later(interrupt,1200,open)
 }
 const cursor=one('.pointer',interrupt)
 cursor.style.left=['76%','28%','62%','51%','72%'][i]
 cursor.style.top=i===3?'8%':'54%'
 replay(cursor)
},-1)
choose('.requests',(i,b)=>{
 all('.sample').forEach((sample,j)=>sample.hidden=j!==i)
 speak($('askmore'),b.textContent,['Done · Black and white','Done · Fold a paper boat','Done · 85','Playing','Done · Receipts','Dinner at seven'][i])
 replay(one('.preview'))
})
let current=0,startX
const gallery=one('.gallery')
function slide(n){
 current=(n+3)%3
 all('button',gallery).forEach((b,i)=>{
 b.setAttribute('aria-pressed',current===i)
 if(i===current)delete b.dataset.side
 else b.dataset.side=(i+1)%3===current?'left':'right'
 })
}
all('button',gallery).forEach((b,i)=>b.onclick=()=>slide(i))
all('.arrows button').forEach((b,i)=>b.onclick=()=>slide(current+(i?1:-1)))
gallery.addEventListener('touchstart',e=>startX=e.touches[0].clientX,{passive:true})
gallery.addEventListener('touchend',e=>{const dx=e.changedTouches[0].clientX-startX;if(Math.abs(dx)>40)slide(current-Math.sign(dx))},{passive:true})
slide(0)
const safety=$('safety'),gate=one('.gate'),send=one('.letter .action')
function resolve(result){gate.hidden=true;send.textContent=result}
choose('#safety .seg',i=>{
 timers.delete(safety)
 gate.hidden=!!i
 send.textContent='Send'
 replay(one('.outbox'))
 if(i){if(reduced.matches)resolve('Sent');else later(safety,800,()=>resolve('Sent'))}
})
all('button',gate).forEach((b,i)=>b.onclick=()=>resolve(i?'Sent':'Draft'))
let first=false,escTimer
function escape(){
 if(frozen)return
 if(!first){first=true;one('.brake button').classList.add('down');escTimer=setTimeout(()=>{first=false;one('.brake button').classList.remove('down')},1600);return}
 clearTimeout(escTimer);first=false;frozen=true
 document.body.classList.add('stopped')
 $('restart').hidden=false
 one('#restart button').focus({preventScroll:true})
}
all('.brake button').forEach(b=>b.onclick=escape)
document.addEventListener('keydown',e=>{if(e.key==='Escape'&&!e.repeat)escape()})
one('#restart button').onclick=()=>{
 frozen=false;document.body.classList.remove('stopped');$('restart').hidden=true;one('.brake button').classList.remove('down')
}
const pair=one('.pair')
all('.monitor')[1].classList.add('received')
all('.switches input').forEach((input,i)=>input.onchange=()=>{
 pair.classList.toggle(i?'reveal':'private',input.checked)
 if(i)all('.secret').forEach(el=>el.textContent=input.checked?'example':'••••••••')
})
one('.phone').onclick=()=>{replay($('link'));speak($('link'),'Add 47 and 38','Done · 85')}
choose('#install .seg',i=>all('#install article').forEach((a,j)=>a.hidden=i!==j),Math.max(0,os-1))
one('#home a').href=links[0].href
one('#home a').textContent=links[0].textContent
one('.build button').onclick=async e=>{
 const b=e.currentTarget,pre=one('.build pre')
 try{await navigator.clipboard.writeText(pre.textContent);b.textContent='Copied'}
 catch{const range=document.createRange();range.selectNodeContents(pre);getSelection().removeAllRanges();getSelection().addRange(range);b.textContent='Text selected'}
}
for(const el of all('.job,.letter .action,#how h2,#askmore .island span'))el.setAttribute('aria-live','polite')
})()
