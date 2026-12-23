from pathlib import Path
from html.parser import HTMLParser
from urllib.parse import urlparse
import json,xml.etree.ElementTree as ET,struct
R=Path(__file__).resolve().parent.parent/'site'
class Page(HTMLParser):
 def __init__(self): super().__init__();self.refs=[];self.ids=[];self.tags=[];self.meta={};self.lang=None;self.h1=0
 def handle_starttag(self,t,attrs):
  a=dict(attrs);self.tags.append(t)
  if t=='html':self.lang=a.get('lang')
  if t=='h1':self.h1+=1
  if 'id' in a:self.ids.append(a['id'])
  for k in ['src','href']:
   if k in a:self.refs.append(a[k])
  if t=='meta':self.meta[a.get('name',a.get('property',''))]=a.get('content','')
  if t=='img':assert 'alt' in a and 'width' in a and 'height' in a
for path,lang in [('index.html','en'),('zh/index.html','zh-CN')]:
 text=(R/path).read_text();p=Page();p.feed(text)
 assert p.lang==lang and p.h1==1 and len(p.ids)==len(set(p.ids))
 assert not set(p.tags)&{'script','form','input','iframe'}
 for ref in p.refs:
  if ref.startswith('#'):assert ref[1:] in p.ids,ref
  elif ref.startswith('/'):
   f=R/ref.lstrip('/');assert f.exists(),ref
  else:assert ref.startswith('https://'),ref
 assert p.meta['description'] and p.meta['og:image'].endswith('/assets/og.png')
 for forbidden in ['Local review draft','not connected','../../docs','5000','zero risk','~0.4','mailto:']:assert forbidden not in text
 print('PASS',path,'language, anchors, metadata, local assets, no forms/scripts')
for p in (R/'assets').glob('*.svg'):ET.parse(p)
w,h=struct.unpack('>II',(R/'assets/og.png').read_bytes()[16:24]);assert (w,h)==(1200,630)
json.loads((R/'vercel.json').read_text());ET.parse(R/'sitemap.xml')
allowed={'index.html','zh/index.html','404.html','styles.css','robots.txt','sitemap.xml','favicon.ico','vercel.json','assets/mark.svg','assets/island.svg','assets/reading.svg','assets/og.png','assets/apple-touch-icon.png'}
actual={str(p.relative_to(R)) for p in R.rglob('*') if p.is_file() and '.vercel' not in p.parts}
assert actual==allowed,(actual-allowed,allowed-actual)
print('PASS deploy allowlist:',len(actual),'files; OG dimensions and SVG/XML/JSON valid')
