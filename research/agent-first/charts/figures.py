from pathlib import Path
from xml.sax.saxutils import escape
import json
p = Path(__file__).resolve().parent
c = json.loads((p.parent / "capacity-results.json").read_text())
f = json.loads((p.parent / "council-benchmark/results.json").read_text())
def draw(name, title, subtitle, panels, footer):
    width, height = 900, 145 + len(panels)*120
    def t(x,y,s,size=16,weight=400,col="#1d2b32"):
        return f'<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" fill="{col}">{escape(str(s))}</text>'
    lines=[f'<svg xmlns="http://www.w3.org/2000/svg" role="img" aria-label="{escape(title)}" viewBox="0 0 {width} {height}" style="font-family:system-ui,sans-serif">',
           f'<title>{escape(title)}</title>', f'<rect width="{width}" height="{height}" rx="14" fill="#f6f9f8"/>',
           t(28,42,title,26,700),t(28,70,subtitle,14,400,"#4f6165")]
    for i,(label,suffix,items,hi) in enumerate(panels):
        y=111+i*120
        lines += [t(28,y,label,17,700),f'<line x1="286" y1="{y+12}" x2="286" y2="{y+94}" stroke="#bac9c4" stroke-width="1"/>']
        for j,(name2,val,color) in enumerate(items):
            yy=y+17+30*j
            lines += [t(28,yy+16,name2,15),f'<rect x="286" y="{yy}" width="{460*val/hi:.2f}" height="20" rx="3" fill="{color}"/>',t(765,yy+16,f"{val:,}{suffix}",16,650)]
    lines += [t(28,height-26,footer,13,400,"#4f6165"),'</svg>']
    (p/name).write_text('\n'.join(lines)+'\n')
teal="#14776d"; gray="#859c9d"; amber="#a76324"
draw("evidence.svg","Agent activity is not human time","Pinned, independently scored synthetic examples.",[
  ("Three overlapping child runs"," s",[("Elapsed agent window",75,teal),("Summed worker runtime",135,gray),("Proved human duration",0,amber)],135),
], "The zero reflects lack of measured duration, not proof nobody worked.")
draw("review.svg","Less noise for the reviewer","Accounting fixture, not a fraud detection rate.",[
 ("Discrepancy queue","",[("Individual notices",2299,gray),("Grouped private packets",793,teal)],2299),
 ("Planted invalid minutes"," min",[("Matched and corrected",12726,teal),("Not distinguishable",2307,amber)],15033),
], "Each grouped packet preserves every disputed minute. Reviewer time was not measured.")
draw("capacity.svg","10,000 connected clients in shadow","Loopback only; no Postgres, authentication, TLS or production stack.",[
 ("Scheduled batch to acknowledgement · 500 pairs/second"," ms",[(x,round(c["steady"][x+"ms"],1),y) for x,y in [("p50",teal),("p95",gray),("p99",amber)]],250),
 ("Scheduled batch to acknowledgement · 2,000 pairs/second"," ms",[(x,round(c["burst"][x+"ms"],1),y) for x,y in [("p50",teal),("p95",gray),("p99",amber)]],250),
], "One 15-second run; 15,000 updates received. Scale is not a verified production limit.")
