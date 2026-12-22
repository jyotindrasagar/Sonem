import math
BG='''<linearGradient id="t" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#d9e2f0"/></linearGradient>
<linearGradient id="b" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#6fa0ff"/><stop offset="1" stop-color="#2a5fdc"/></linearGradient>
<linearGradient id="n" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#4c5f82"/><stop offset="1" stop-color="#27364f"/></linearGradient>
<filter id="s" filterUnits="userSpaceOnUse" x="0" y="0" width="512" height="512"><feDropShadow dx="7" dy="10" stdDeviation="9" flood-color="#1c3260" flood-opacity=".28"/></filter>
<clipPath id="c"><rect x="32" y="32" width="448" height="448" rx="116"/></clipPath>'''
def tile(f): return f'<rect x="32" y="32" width="448" height="448" rx="116" fill="url(#{f})"/>'
def rim(): return '<rect x="35" y="35" width="442" height="442" rx="113" fill="none" stroke="#fff" stroke-opacity=".55" stroke-width="6"/>'
def r(x,y,w,h,f,rx=None,e=''): return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{min(w,h)/2 if rx is None else rx}" fill="{f}" {e}/>'
D={}
# 1 rows of a sound list that read as an S
D['1-stack']=('Stack','Rows of sounds form an S. The blue one is the sound you found.',
 tile('t')+'<g filter="url(#s)">'+r(156,120,232,42,'url(#n)')+r(124,177,96,42,'url(#n)')+r(150,235,212,42,'url(#b)')+r(292,293,96,42,'url(#n)')+r(124,350,232,42,'url(#n)')+'</g>'+rim())
# 2 piano keys fill the tile
k='<g clip-path="url(#c)">'+tile('n')
for i,f in enumerate(['url(#t)','url(#b)','url(#t)']): k+=r(32+i*152,20,144,460,f,22)
k+='<g filter="url(#s)">'+r(134,0,92,276,'url(#n)',24)+r(286,0,92,276,'url(#n)',24)+'</g>'
for x,h in [(212,34),(249,70),(286,46)]: k+=r(x-1,372-h/2,18,h,'#fff')
D['2-key']=('Soft key','The app\'s piano, with the key you picked lit up and playing.',k+'</g>'+rim())
# 3 dial with a waveform ring
g=''
L=[22,34,50,30,44,62,40,56,70,56,40,62,44,30,50,34,22]
for i,l in enumerate(L):
  a=-135+i*270/16
  g+=f'<rect x="247" y="{256-132-l}" width="18" height="{l}" rx="9" fill="#fff" fill-opacity="{1 if i<=10 else .42}" transform="rotate({a} 256 256)"/>'
D['3-dial']=('Dial','A knob you turn, with the waveform wrapped around it.',
 tile('b')+g+'<circle cx="256" cy="256" r="108" fill="url(#t)" filter="url(#s)"/>'+'<rect x="244" y="164" width="24" height="62" rx="12" fill="#ff8a5c" transform="rotate(33.75 256 256)"/>'+rim())
# 4 S as one upright wave, two tones
D['4-wave-s']=('Wave S','One sound wave stood upright. It is also the letter S.',
 tile('t')+'<g fill="none" stroke-width="66" stroke-linecap="round" transform="translate(256 256) scale(.8) translate(-256 -256)"><path d="M176 334A80 80 0 1 0 256 256" transform="translate(0 0)" stroke="#9fbdf5"/><path d="M336 178A80 80 0 1 0 256 256" stroke="url(#b)" filter="url(#s)"/></g>'+rim())
# 5 find similar
D['5-twins']=('Twins','Two sounds overlapping: the Find similar idea.',
 tile('t')+'<g filter="url(#s)"><circle cx="198" cy="256" r="112" fill="url(#b)"/></g><circle cx="314" cy="256" r="112" fill="#9fbdf5" fill-opacity=".82"/>'
 '<path d="M256 160.2A112 112 0 0 1 256 351.8A112 112 0 0 1 256 160.2Z" fill="#2450bd"/>'
 +r(217,232,18,48,'#fff')+r(247,206,18,100,'#fff')+r(277,232,18,48,'#fff')+rim())
# 6 cassette with a face
D['6-tape']=('Tape','A little cassette with a face. Reels for eyes, a wave for a smile.',
 tile('b')+'<g filter="url(#s)">'+r(92,142,328,228,'url(#t)',52)+'</g>'
 '<circle cx="186" cy="226" r="37" fill="url(#n)"/><circle cx="326" cy="226" r="37" fill="url(#n)"/><circle cx="197" cy="215" r="12" fill="#fff"/><circle cx="337" cy="215" r="12" fill="#fff"/>'
 +''.join(r(x-8,y-h/2,16,h,'#3a76ee') for x,y,h in [(192,298,22),(218,308,30),(244,313,38),(270,313,38),(296,308,30),(322,298,22)])+rim())
# 7 S that is a music note
D['7-song']=('Song','An S that ends in a note head, so it reads as a letter and a song.',
 tile('b')+'<g filter="url(#s)"><path d="M338 176C326 128 268 112 226 134C178 160 184 216 236 240L280 260C338 288 338 352 290 376C262 390 226 386 200 366" fill="none" stroke="url(#t)" stroke-width="46" stroke-linecap="round"/><ellipse cx="186" cy="354" rx="58" ry="43" fill="url(#t)" transform="rotate(-24 186 354)"/></g>'+rim())
# 8 SON with the O as a dial
F='font-family="Segoe UI Variable Display,Segoe UI" font-weight="700"'
D['8-son']=('Son','The first three letters, with the O as one of the app\'s dials.',
 tile('t')+f'<text x="66" y="312" font-size="166" {F} fill="#27364f">S</text><text x="334" y="312" font-size="166" {F} fill="#27364f">N</text><circle cx="248" cy="254" r="66" fill="url(#b)" filter="url(#s)"/><rect x="240" y="198" width="16" height="42" rx="8" fill="#fff" transform="rotate(35 248 254)"/>'+rim())
# 9 S cut out of waveform bars
D['9-bars-s']=('Sound S','A big S cut from waveform bars.',
 '<mask id="m"><path d="M340 180C326 122 270 110 226 128C168 154 176 218 236 238L282 254C344 278 346 350 286 382C240 402 180 386 170 326" fill="none" stroke="#fff" stroke-width="66" stroke-linecap="round"/></mask>'+tile('b')+'<g mask="url(#m)">'+''.join(r(x,60,19,400,'#fff',0) for x in range(130,390,28))+'</g>'+rim())
cards=''
for i,(k,(n,d,b)) in enumerate(D.items()):
  open(k+'.svg','w',encoding='utf-8').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><defs>{BG}</defs>{b}</svg>')
  im=lambda s:f'<img src="{k}.svg" width="{s}" height="{s}">'
  bar=''.join(im(s) for s in(48,32,24,16))
  cards+=f'<div class="c"><div class="m">{im(230)}</div><h2>{i+1}. {n}</h2><p>{d}</p><div class="w">{im(30)}<b>Sonem</b><i>File</i><i>Edit</i><i>Playback</i><i>View</i><i>Help</i></div><div class="z"><span>{bar}</span><span class="k">{bar}</span></div></div>'
open('sheet.html','w',encoding='utf-8').write('''<meta charset=utf-8><style>body{margin:0;padding:36px;background:#e8edf5;font-family:"Segoe UI Variable Display","Segoe UI";color:#27364f;width:1428px}
.g{display:grid;grid-template-columns:repeat(3,1fr);gap:32px}.c{border-radius:32px;padding:28px;box-shadow:9px 9px 20px #c3ccdb,-9px -9px 20px #fff}
.m{text-align:center}.m img{filter:drop-shadow(8px 12px 14px #a9b7cd)}h2{font-size:23px;margin:14px 0 4px}p{margin:0;font-size:16px;line-height:1.4;color:#5f6e88;height:46px}
.w{display:flex;align-items:center;gap:9px;font-size:20px;margin:16px 0;padding:10px 12px;border-radius:12px 12px 0 0;background:#f1f5fb}.w i{font-style:normal;font-size:15px;margin-left:9px}.w b{font-weight:600;letter-spacing:-.02em}.z{display:flex;gap:12px}.z span{flex:1;display:flex;align-items:center;justify-content:space-around;background:#f7f9fd;border-radius:14px;padding:9px}.z .k{background:#1c212c}</style><div class=g>'''+cards+'</div>')
