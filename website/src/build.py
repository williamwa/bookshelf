"""Build the bilingual static website into ../site (standard library only)."""
import json, os, html
from pathlib import Path
SRC=Path(__file__).resolve().parent
OUT=SRC.parent/'site'
BASE=os.environ.get('SITE_URL','https://shelfmere.vercel.app').rstrip('/')
C=json.loads((SRC/'content.json').read_text())
def e(s): return html.escape(s,quote=True)
def lines(s): return '<br>'.join(e(s).split('\n'))
def brand(): return '<img src="/assets/mark.svg" width="42" height="42" alt=""><span>Shelfmere <small lang="zh-CN">书屿</small></span>'
for key,c in C.items():
 path='/' if key=='en' else '/zh/'
 other='zh-CN' if key=='en' else 'en'
 cards=''.join(f'<article><span class="number">{n}</span><h3>{e(t)}</h3><p>{e(p)}</p></article>' for n,t,p in c['features'])
 principles=''.join(f'<article><h3>{e(t)}</h3><p>{e(p)}</p></article>' for t,p in c['principles'])
 faq=''.join(f'<details><summary>{e(q)}<span aria-hidden="true">+</span></summary><p>{e(a)}</p></details>' for q,a in c['faq'])
 nav=''.join(f'<a href="#{id}">{e(t)}</a>' for id,t in zip(['experience','approach','project'],c['nav']))
 doc=f'''<!doctype html>
<html lang="{c['lang']}">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="theme-color" content="#234d3c">
<title>{e(c['title'])}</title><meta name="description" content="{e(c['description'])}">
<link rel="canonical" href="{BASE}{path}"><link rel="alternate" hreflang="en" href="{BASE}/"><link rel="alternate" hreflang="zh-CN" href="{BASE}/zh/"><link rel="alternate" hreflang="x-default" href="{BASE}/">
<meta property="og:type" content="website"><meta property="og:site_name" content="Shelfmere · 书屿"><meta property="og:title" content="{e(c['title'])}"><meta property="og:description" content="{e(c['description'])}"><meta property="og:url" content="{BASE}{path}"><meta property="og:image" content="{BASE}/assets/og.png"><meta property="og:image:width" content="1200"><meta property="og:image:height" content="630"><meta property="og:image:alt" content="Shelfmere · 书屿 — A quiet home for your books"><meta property="og:locale" content="{'en_US' if key=='en' else 'zh_CN'}"><meta name="twitter:card" content="summary_large_image"><meta name="twitter:title" content="{e(c['title'])}"><meta name="twitter:description" content="{e(c['description'])}"><meta name="twitter:image" content="{BASE}/assets/og.png">
<link rel="icon" href="/assets/mark.svg" type="image/svg+xml"><link rel="icon" href="/favicon.ico" sizes="32x32"><link rel="apple-touch-icon" href="/assets/apple-touch-icon.png"><link rel="stylesheet" href="/styles.css">
</head><body id="top"><a class="skip" href="#main">{e(c['skip'])}</a>
<header class="site-header wrap"><a class="brand" href="{path}" aria-label="Shelfmere · 书屿">{brand()}</a><nav aria-label="{e(c['navLabel'])}">{nav}<a class="language" href="{c['switchPath']}" lang="{other}" hreflang="{other}" aria-label="{c['switchLabel']}">{c['switch']}</a></nav></header>
<main id="main">
<section class="hero wrap"><div class="hero-copy"><p class="eyebrow">{e(c['eyebrow'])}</p><h1>{e(c['hero1'])}<br><em>{e(c['hero2'])}</em></h1><p class="intro">{e(c['intro'])}</p><div class="actions"><a class="button" href="#experience">{e(c['primary'])}<span aria-hidden="true">↘</span></a><a class="text-link" href="https://github.com/williamwa/shelfmere">{e(c['secondary'])} <span aria-hidden="true">↗</span></a></div><p class="hero-note">{e(c['heroNote'])}</p></div><figure class="hero-art"><img src="/assets/island.svg" width="700" height="620" alt="{e(c['artAlt'])}" fetchpriority="high"><figcaption>{e(c['artCaption'])}</figcaption></figure></section>
<div class="qualities wrap">{''.join(f'<span><i aria-hidden="true">✦</i> {e(t)}</span>' for t in c['strip'])}<span class="status"><i aria-hidden="true"></i>{e(c['status'])}</span></div>
<section id="experience" class="section wrap"><div class="section-heading"><p class="eyebrow">{e(c['featureEyebrow'])}</p><h2>{e(c['featureTitle'])}</h2><p>{e(c['featureIntro'])}</p></div><div class="feature-grid">{cards}</div></section>
<section class="reading wrap"><figure><img src="/assets/reading.svg" width="680" height="560" alt="{e(c['readingAlt'])}" loading="lazy"><figcaption>{e(c['readingCaption'])}</figcaption></figure><div class="reading-copy"><p class="eyebrow">{e(c['readingEyebrow'])}</p><h2>{lines(c['readingTitle'])}</h2><p>{e(c['readingText'])}</p><ul>{''.join('<li>'+e(t)+'</li>' for t in c['readingBullets'])}</ul></div></section>
<section id="approach" class="section approach wrap"><div class="section-heading"><p class="eyebrow">{e(c['approachEyebrow'])}</p><h2>{e(c['approachTitle'])}</h2></div><div class="principles">{principles}</div></section>
<section id="project" class="project wrap"><div><p class="eyebrow">{e(c['projectEyebrow'])}</p><h2>{lines(c['projectTitle'])}</h2><span class="status"><i aria-hidden="true"></i>{e(c['status'])}</span></div><div><p>{e(c['projectText'])}</p><p>{e(c['projectNote'])}</p><a class="button" href="https://github.com/williamwa/shelfmere">{e(c['projectCTA'])}<span aria-hidden="true">↗</span></a><p class="small">{e(c['projectSmall'])}</p></div></section>
<section class="section faq wrap"><div class="section-heading"><p class="eyebrow">{e(c['faqEyebrow'])}</p><h2>{e(c['faqTitle'])}</h2></div><div>{faq}</div></section>
<section class="closing wrap"><img src="/assets/mark.svg" width="66" height="66" alt=""><h2>{e(c['closing'])}</h2><p>{e(c['closingText'])}</p><a class="text-link" href="https://github.com/williamwa/shelfmere">{e(c['projectCTA'])} <span aria-hidden="true">↗</span></a></section>
</main><footer class="wrap"><div class="footer-main"><a class="brand" href="{path}">{brand()}</a><p>{e(c['footerTag'])}</p><a href="https://github.com/williamwa/shelfmere">{e(c['footerProject'])} ↗</a><a href="#top">{e(c['footerTop'])}</a></div><div class="footer-fine"><p>{e(c['footerNote'])}</p><p>{e(c['updated'])}</p></div></footer></body></html>'''
 target=OUT/('index.html' if key=='en' else 'zh/index.html');target.parent.mkdir(parents=True,exist_ok=True);target.write_text(doc)
(OUT/'robots.txt').write_text(f'User-agent: *\nAllow: /\nSitemap: {BASE}/sitemap.xml\n')
(OUT/'sitemap.xml').write_text(f'<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>{BASE}/</loc></url><url><loc>{BASE}/zh/</loc></url></urlset>\n')
(OUT/'404.html').write_text('''<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="robots" content="noindex"><title>Page not found · Shelfmere 书屿</title><link rel="stylesheet" href="/styles.css"><link rel="icon" href="/assets/mark.svg"><main class="closing wrap"><img src="/assets/mark.svg" width="66" height="66" alt=""><h1>This page has drifted away.</h1><p lang="zh-CN">这一页，暂时漂远了。</p><div class="actions"><a class="button" href="/">Return home</a><a class="text-link" href="/zh/" lang="zh-CN">返回首页</a></div></main></html>''')
print('Built English + Chinese pages, 404, sitemap and robots for',BASE)
