//! Detector version 5. Coordinates refer to a 1600-wide page.
use crate::{J,text::space};
use std::collections::{HashMap,HashSet};
type Rect=[f64;4];
type Point=[f64;2];
fn rect(j:&J)->Rect{[j[0].f(),j[1].f(),j[2].f(),j[3].f()]}
fn bounds(l:&J)->Rect{[l["x"].f(),l["y"].f(),l["w"].f(),l["h"].f()]}
fn rows(v:&J)->Vec<Rect>{v.arr().iter().map(rect).collect()}
fn row<const N:usize>(r:[f64;N])->J{J::List(r.into_iter().map(J::from).collect())}
fn rounded(x:f64)->f64{format!("{x:.1}").parse().unwrap_or_default()}
fn r(x:f64)->i64{x.round_ties_even() as i64}
fn order(x:f64,y:f64)->std::cmp::Ordering{x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)}
fn center([x,y,w,h]:Rect)->Point{[x+w/2.,y+h/2.]}
fn near([px,py]:Point,[x,y,w,h]:Rect,d:f64)->bool{
    x-d<=px&&px<=x+w+d&&y-d<=py&&py<=y+h+d
}
fn within(a:Rect,b:Rect)->bool{
    a[0]>=b[0]-3.&&a[1]>=b[1]-3.&&a[0]+a[2]<=b[0]+b[2]+3.&&a[1]+a[3]<=b[1]+b[3]+3.
}
fn same(a:Rect,b:Rect,d:f64)->bool{(0..4).all(|k|(a[k]-b[k]).abs()<=d)}
pub fn layout(pages:&[J])->J{
    let mut boxes=vec![];
    for p in pages{
        for shape in p["shapes"].arr(){
            let a=rect(shape);
            let found=|b:&J|same(a,rect(b),12.);
            if !boxes.iter().any(found) && pages.iter().filter(|p|p["shapes"].arr().iter().any(found)).count() as f64>=(0.6*pages.len() as f64).max(3.){
                boxes.push(shape.clone());if boxes.len()>=120{return boxes.into()}
            }
        }
    }
    boxes.into()
}
fn distance([x,y]:Point,[a,b,c,d]:Rect)->f64{
    let (dx,dy)=(c-a,d-b);let den=dx*dx+dy*dy;
    let t=if den==0.{0.}else{(((x-a)*dx+(y-b)*dy)/den).clamp(0.,1.)};
    ((x-a-t*dx).powi(2)+(y-b-t*dy).powi(2)).sqrt()
}
fn beside([a,b,c,d]:Rect,[x,y,w,h]:Rect)->bool{
    let side=|a:f64,b:f64,d:f64,x:f64,y:f64,w:f64,h:f64|{
        let ov=b.max(d).min(y+h)-b.min(d).max(y);
        !(x..=x+w).contains(&a)&&(a-x).abs().min((a-(x+w)).abs())<=40.&&ov>0.6*h&&ov>=0.6*(d-b).abs()
    };
    if (a-c).abs()<2.{side(a,b,d,x,y,w,h)}
    else{(b-d).abs()<2.&&side(b,a,c,y,x,h,w)}
}
fn ends([a,b,c,d]:Rect)->[Point;2]{[[a,b],[c,d]]}
fn touches(a:Rect,b:Rect)->bool{
    ends(a).iter().any(|&p|distance(p,b)<=6.)||ends(b).iter().any(|&p|distance(p,a)<=6.)
}
fn close(a:Point,b:Point,d:f64)->bool{(a[0]-b[0]).abs()<d&&(a[1]-b[1]).abs()<d}
fn links(segs:&[Rect],heads:&[Point],nodes:&[Rect])->Vec<(usize,usize,bool)>{
    let mut cand=vec![];
    for (i,&s) in segs.iter().enumerate(){
        let m=[(s[0]+s[2])/2.,(s[1]+s[3])/2.];
        if nodes.iter().any(|&b|near(m,b,4.)){continue}
        if nodes.iter().any(|&b|beside(s,b))&&!segs.iter().enumerate().any(|(j,&b)|i!=j&&touches(s,b)){continue}
        cand.push(s)
    }
    let mut parent=(0..cand.len()).collect::<Vec<_>>();
    fn find(p:&mut [usize],mut i:usize)->usize{while p[i]!=i{p[i]=p[p[i]];i=p[i]}i}
    for (i,&a) in cand.iter().enumerate(){
        for (j,&b) in cand.iter().enumerate().skip(i+1){
            if touches(a,b){let k=find(&mut parent,i);parent[k]=find(&mut parent,j)}
        }
    }
    let mut nets=Vec::<Vec<Point>>::new();let mut ids=HashMap::new();
    for (i,&s) in cand.iter().enumerate(){
        let k=*ids.entry(find(&mut parent,i)).or_insert_with(||{nets.push(vec![]);nets.len()-1});
        nets[k].extend(ends(s));
    }
    let mut edges=vec![];let mut seen=HashSet::new();
    let mut add=|e|if seen.insert(e){edges.push(e)};
    for net in nets{
        let mut touched=vec![];
        for (i,&b) in nodes.iter().enumerate(){
            let mut head=false;let mut found=false;
            for &p in &net{
                if near(p,b,18.){found=true;if heads.iter().any(|&h|close(h,p,28.)){head=true;break}}
            }
            if found{touched.push((i,head))}
        }
        if touched.len()<2{continue}
        let directed=touched.iter().any(|t|t.1);
        if directed&&touched.iter().any(|t|!t.1){
            for &(i,_) in touched.iter().filter(|t|!t.1){
                for &(j,_) in touched.iter().filter(|t|t.1){add((i,j,true))}
            }
        }else{
            let root=touched.iter().map(|v|v.0).min_by(|&i,&j|order(nodes[i][1],nodes[j][1]).then(order(nodes[i][0],nodes[j][0]))).unwrap();
            for (i,_) in touched{if i!=root{add((root,i,directed))}}
        }
    }
    edges
}
fn paired(nodes:&[Rect],test:impl Fn(Rect,Rect)->bool)->usize{
    nodes.iter().enumerate().filter(|&(i,&a)|nodes.iter().enumerate().any(|(j,&b)|i!=j&&test(a,b))).count()
}
fn table(lines:&[Rect],nodes:&[Rect])->bool{
    let mut groups=HashMap::new();
    for &[a,b,c,d] in lines{
        let (horizontal,x,y,value)=if (b-d).abs()<2.{(true,a,c,b)}else if (a-c).abs()<2.{(false,b,d,a)}else{continue};
        let set=groups.entry((horizontal,r(x.min(y)/8.),r(x.max(y)/8.))).or_insert_with(HashSet::new);
        set.insert(r(value));if set.len()>=3{return true}
    }
    nodes.len()>=4&&paired(nodes,|[a,b,w,h],[x,y,u,v]|{
        let gap=(x-(a+w)).max(a-(x+u));let other=(y-(b+h)).max(b-(y+v));
        gap.abs()<=6.&&other<0.||other.abs()<=6.&&gap<0.
    }) as f64>=0.6*nodes.len() as f64
}
fn scattered(nodes:&[Rect])->bool{
    (paired(nodes,|[x,y,w,h],[a,b,u,v]|{
        (x-a).abs()<=20.||((x+w/2.)-(a+u/2.)).abs()<=20.||(y-b).abs()<=20.||((y+h/2.)-(b+v/2.)).abs()<=20.||
        (x+w).min(a+u)-x.max(a)>=0.6*w.min(u)||(y+h).min(b+v)-y.max(b)>=0.6*h.min(v)
    }) as f64)<0.8*nodes.len() as f64
}
fn at_labels(lines:&[Rect],segs:&[Rect],short:&[Rect])->usize{
    let mut count=0;
    for &l in lines{
        let [a,b]=ends(l);
        let labels=|p|short.iter().enumerate().filter_map(|(k,&q)|near(p,q,40.).then_some(k)).collect::<Vec<_>>();
        let (la,lb)=(labels(a),labels(b));
        if la.is_empty()&&lb.is_empty(){continue}
        let end=if la.is_empty(){a}else{b};
        if !la.iter().any(|x|lb.iter().any(|y|x!=y))&&!segs.iter().any(|&s|distance(end,s)<=14.&&
            !ends(s).iter().any(|&p|close(p,a,1.)||close(p,b,1.))){continue}
        if [0.3,0.5,0.7].iter().any(|&t|short.iter().any(|&q|near([a[0]+(b[0]-a[0])*t,a[1]+(b[1]-a[1])*t],q,6.))){continue}
        count+=1
    }
    count
}
fn shape_nodes(shapes:&[Rect],text:&[&J])->Vec<(Rect,Vec<usize>)>{
    let mut boxes=shapes.iter().copied().filter(|&a|!shapes.iter().any(|&b|a!=b&&within(a,b)&&a[3]>=0.5*b[3]&&b[2]*b[3]>a[2]*a[3])).collect::<Vec<_>>();
    boxes.sort_by(|a,b|order(a[2]*a[3],b[2]*b[3]));
    let mut used=HashSet::new();let mut nodes=vec![];
    for b in boxes{
        let mut inside=text.iter().enumerate().filter_map(|(i,l)|near(center(bounds(l)),b,4.).then_some(i)).collect::<Vec<_>>();
        if inside.len() as f64>(0.6*text.len() as f64).max(3.){continue}
        inside.retain(|&i|used.insert(i));
        if !inside.is_empty(){nodes.push((b,inside))}
    }
    nodes.sort_by(|(a,_),(b,_)|r(a[1]/20.).cmp(&r(b[1]/20.)).then(order(a[0],b[0])));
    nodes
}
pub fn decide(v:&J,ras:&J,lines:&[J],layout:&J)->J{
    let (gone,shapes):(Vec<_>,Vec<_>)=rows(&v["shapes"]).into_iter().partition(|&a|layout.arr().iter().any(|b|same(a,rect(b),12.)));
    let text=lines.iter().filter(|l|l["t"].truth()&&!gone.iter().any(|&b|near(center(bounds(l)),b,4.))).collect::<Vec<_>>();
    let h=if v["h"].truth(){v["h"].f()}else{900.};
    let short=text.iter().filter(|l|l["y"].f()>0.18*h&&l["t"].s().split(space).filter(|s|!s.is_empty()).count()<=5).map(|l|bounds(l)).collect::<Vec<_>>();
    let mut xs=short.iter().map(|b|b[0]).collect::<Vec<_>>();
    xs.sort_by(|&a,&b|order(a,b));
    let mut columns=0usize;let mut last=f64::NEG_INFINITY;
    for x in xs{if x-last>60.{last=x;columns+=1}}
    let mut f=obj!("text_lines"=>text.len(),"short_lines"=>short.len(),"columns"=>columns);
    let nodes=shape_nodes(&shapes,&text).into_iter().map(|(b,_)|b).collect::<Vec<_>>();
    let drawn=rows(&v["lines"]);
    let segs=if v["segs"].null(){drawn.clone()}else{rows(&v["segs"])};
    let heads=v["heads"].arr().iter().map(|p|[p[0].f(),p[1].f()]).collect::<Vec<_>>();
    let attached=heads.iter().filter(|&&h|drawn.iter().any(|&l|ends(l).iter().any(|&p|close(h,p,28.)))).count();
    let arrows=rows(&v["arrows"]).iter().filter(|a|layout.arr().is_empty()||shapes.contains(a)).count();
    let links=links(&segs,&heads,&nodes).len();let boxes=nodes.len();
    if v.truth(){
        f.set("shapes",shapes.len());f.set("boxes_with_text",boxes);f.set("connectors",drawn.len());
        f.set("arrow_heads",attached);f.set("loose_heads",heads.len()-attached);f.set("arrow_shapes",arrows);f.set("links",links);f.set("image_area",&v["image_area"]);
        if !gone.is_empty(){f.set("layout_shapes",gone.len())}
    }
    let rb=ras["boxes"].i();let re=ras["h_edges"].i()+ras["v_edges"].i();
    if ras.truth(){f.set("raster_boxes",rb);f.set("raster_frames",&ras["frames"]);f.set("raster_edges",re)}
    let table=table(&drawn,&nodes);
    let listed=links+arrows+attached==0&&boxes>=2&&paired(&nodes,|a,b|(a[0]-b[0]).abs()<=16.&&(a[2]-b[2]).abs()<=16.) as f64>=0.8*boxes as f64;
    if table{f.set("table",true)}
    if listed{f.set("list",true)}
    let reason=if table&&links==0&&attached<2||listed{String::new()}
        else if boxes>=3&&(links+arrows>0||scattered(&nodes)){
            let mut s=format!("{boxes} boxes with text");
            if links>0{s+=&format!(", {links} connections")}
            if arrows>0{s+=&format!(", {arrows} block arrows")}
            if links+arrows==0{s+=", scattered"}s
        }else if boxes>=2&&links+arrows>0{
            format!("{boxes} boxes with text joined by {}",if arrows>0{"arrows"}else{"lines/arrows"})
        }else if drawn.len()>=2&&short.len()>=3&&columns>=3&&at_labels(&drawn,if segs.is_empty(){&drawn}else{&segs},&short)>=2{
            format!("{} lines between short labels in {columns} columns (tree)",drawn.len())
        }else if rb>=3{format!("{rb} boxes in the picture of the slide")}
        else if rb>=2&&re>=10&&columns>=2{format!("{rb} boxes + {re} straight edges in the picture")}
        else{String::new()};
    let yes=!reason.is_empty();
    let reason=if yes{reason}else if table{"table".into()}else if listed{"list of boxes".into()}else if boxes>=3{"boxes in rows/columns, no links".into()}else{"text slide".into()};
    obj!("diagram"=>yes,"f"=>f,"reason"=>reason)
}

fn tags<'a>(s:&'a str,tag:&str)->Vec<&'a str>{
    let mut out=vec![];let mut left=s;
    while let Some((_,tail))=left.split_once(tag){
        if tail.starts_with(crate::text::word){left=tail;continue}
        let Some((body,next))=tail.split_once('>')else{break};
        out.push(body);left=next;
        if out.len()>=100000{break}
    }out
}
pub fn attr<'a>(s:&'a str,k:&str)->&'a str{
    let needle=format!("{k}=\"");
    s.match_indices(&needle).find_map(|(n,_)|{
        if n>0&&!s[..n].ends_with(space){return None}
        s[n+needle.len()..].split_once('"').map(|p|p.0)
    }).unwrap_or("")
}
fn number(s:&str)->Option<(f64,usize)>{
    let bytes=s.as_bytes();
    let mut n=usize::from(matches!(bytes.first(),Some(b'+'|b'-')));
    while bytes.get(n).is_some_and(u8::is_ascii_digit){n+=1}
    if bytes.get(n)==Some(&b'.'){
        n+=1;while bytes.get(n).is_some_and(u8::is_ascii_digit){n+=1}
    }
    if matches!(bytes.get(n),Some(b'e'|b'E')){
        let a=n;n+=1;
        n+=usize::from(matches!(bytes.get(n),Some(b'+'|b'-')));
        if !bytes.get(n).is_some_and(u8::is_ascii_digit){n=a}
        else{while bytes.get(n).is_some_and(u8::is_ascii_digit){n+=1}}
    }
    if n==0{return None}
    let x=s[..n].parse::<f64>().ok()?;x.is_finite().then_some((x,n))
}
fn matrix(t:&str)->Option<[f64;6]>{
    let mut s=t.split_once("matrix(")?.1.split_once(')')?.0;
    let mut a=[0.;6];
    for x in &mut a{
        s=s.trim_start_matches(|c:char|c==','||c.is_ascii_whitespace());
        let (v,k)=number(s)?;*x=v;s=&s[k..]
    }
    s.trim().is_empty().then_some(a)
}
fn subpaths(mut s:&str,m:Option<[f64;6]>,scale:f64,mut record:impl FnMut(&[Point],bool,bool)->bool){
    let mut cmd=' ';let mut cur=[0.;2];let mut pts=vec![];let mut curve=false;
    let [a,b,c,d,e,f]=m.unwrap_or([1.,0.,0.,1.,0.,0.]);
    let mut nums=[0.;6];let mut count=0;
    while let Some(ch)=s.chars().next(){
        if "MLCZHVQmlczhvq".contains(ch){
            cmd=ch;count=0;
            if "CcQq".contains(ch){curve=true}
            if "Zz".contains(ch){
                if !record(&pts,true,curve){return}
                pts.clear();curve=false;
            }
            s=&s[1..];continue
        }
        let Some((v,n))=number(s)else{s=&s[ch.len_utf8()..];continue};s=&s[n..];
        let upper=cmd.to_ascii_uppercase();
        let need:usize=match upper{'M'|'L'=>2,'C'=>6,'Q'=>4,'H'|'V'=>1,_=>continue};
        nums[count]=v;count+=1;if count<need{continue}
        count=0;
        if upper=='M'{
            if !pts.is_empty()&&!record(&pts,false,curve){return}
            pts.clear();curve=false;
            cmd=if cmd=='M'{'L'}else{'l'};
        }
        let rel=cmd.is_ascii_lowercase();
        if upper!='V'{cur[0]=nums[need.saturating_sub(2)]+if rel{cur[0]}else{0.}}
        if upper!='H'{cur[1]=nums[need-1]+if rel{cur[1]}else{0.}}
        pts.push([(a*cur[0]+c*cur[1]+e)*scale,(b*cur[0]+d*cur[1]+f)*scale]);
        if pts.len()>200000{return}
    }
    if !pts.is_empty(){record(&pts,false,curve);}
}
fn style<'a>(tag:&'a str,k:&str)->&'a str{
    let v=attr(tag,k);
    if !v.is_empty(){return v.trim()}
    attr(tag,"style").split_once(&format!("{k}:")).map_or("",|x|x.1.split(';').next().unwrap_or("").trim())
}
pub fn vector(svg:&str)->J{
    let head=tags(svg,"<svg").first().copied().unwrap_or("");
    let dim=|k|number(attr(head,k)).map(|x|x.0);
    let (sw,sh)=dim("width").zip(dim("height")).unwrap_or((1600.,900.));
    let scale=if sw>0.{1600./sw}else{1.};let height=sh*scale;
    let mut body=svg.to_owned();
    for tag in ["defs","clipPath","mask","pattern"]{
        let (start,end)=(format!("<{tag}"),format!("</{tag}>"));
        let mut left=body.as_str();let mut out=String::new();
        while let Some((s,tail))=left.split_once(&start){
            let Some((_,after))=tail.split_once(&end)else{break};
            out.push_str(s);left=after;
        }
        out.push_str(left);body=out
    }
    let (mut shapes,mut lines,mut heads,mut arrows,mut segs)=(vec![],vec![],vec![],vec![],vec![]);
    let mut seen=HashSet::new();let mut count=0usize;
    for path in tags(&body,"<path"){
        let stroke=style(path,"stroke");let stroked=!matches!(stroke,""|"none");
        let filled=style(path,"fill")!="none"&&!matches!(attr(path,"fill-opacity"),"0"|"0.0");
        subpaths(attr(path,"d"),matrix(attr(path,"transform")),scale,|points,closed,curved|{
            count+=1;if count>4000{return false}
            if points.len()<2{return true}
            let first=points[0];let last=points[points.len()-1];
            let [mut x,mut y]=first;let [mut u,mut v]=first;
            for &[a,b] in points{x=x.min(a);y=y.min(b);u=u.max(a);v=v.max(b)}
            let (w,h)=(u-x,v-y);
            let closed=closed||points.len()>2&&close(first,last,0.5);
            if closed&&(filled||stroked)&&points.len()>=3{
                if (40.0..1440.).contains(&w)&&h>=24.&&h<0.85*height&&w*h<720.*height{
                    let b=[x,y,w,h];
                    if seen.insert(b.map(|a|r(a/4.))){
                        let shape=row(b.map(rounded));
                        if !curved&&points.iter().map(|p|p.map(r)).collect::<HashSet<_>>().len()==7{arrows.push(shape.clone())}
                        shapes.push(shape)
                    }
                }else if filled&&w.max(h)<=40.&&points.len()<=5&&w.min(h)>8.{
                    heads.push(row([(x+u)/2.,(y+v)/2.].map(rounded)))
                }else if filled&&w.min(h)<=8.&&(12.0..1520.).contains(&w.max(h)){
                    let ln=if w>=h{[x,(y+v)/2.,u,(y+v)/2.]}else{[(x+u)/2.,y,(x+u)/2.,v]};
                    segs.push(row(ln.map(rounded)))
                }
            }else if stroked&&!closed{
                let mut length=0.;
                for p in points.windows(2){
                    let a=p[0];let b=p[1];let d=((b[0]-a[0]).powi(2)+(b[1]-a[1]).powi(2)).sqrt();
                    if d>=4.&&segs.len()<600{segs.push(row([a[0],a[1],b[0],b[1]].map(rounded)))}
                    length+=d;
                }
                if length>=24.&&w.max(h)<1120.{lines.push(row([first[0],first[1],last[0],last[1]].map(rounded)))}
            }
            true
        });
        if count>4000{break}
    }
    let sizes=tags(svg,"<image").into_iter().map(|t|(attr(t,"id"),t)).collect::<HashMap<_,_>>();
    let mut area=0f64;
    let uses=tags(&body,"<use");
    for (id,tr) in uses.iter().map(|u|(attr(u,"xlink:href").strip_prefix('#').unwrap_or(""),attr(u,"transform"))).chain([("","")]){
        let Some(t)=sizes.get(id)else{continue};
        let (Ok(mut w),Ok(mut h))=(attr(t,"width").parse::<f64>(),attr(t,"height").parse::<f64>())else{continue};
        for [a,b,c,d,_,_] in [matrix(attr(t,"transform")),matrix(tr)].into_iter().flatten(){(w,h)=((w*a).abs()+(h*c).abs(),(w*b).abs()+(h*d).abs())}
        area=area.max((w*scale*h*scale/(1600.*height)).min(1.))
    }
    obj!("w"=>1600,"h"=>rounded(height),"shapes"=>shapes,"lines"=>lines,"heads"=>heads,"arrows"=>arrows,"segs"=>segs,"paths"=>count,"image_area"=>format!("{area:.3}").parse::<f64>().unwrap_or_default())
}
fn runs(outer:usize,inner:usize,min:usize,pixel:impl Fn(usize,usize)->u8)->Option<Vec<[usize;4]>>{
    let max=(0.85*inner as f64) as usize;
    let mut out=Vec::<[usize;4]>::new();
    for y in 1..outer{
        let mut start=None;
        for x in 0..=inner{
            if x<inner&&pixel(y,x).abs_diff(pixel(y-1,x))>48{start.get_or_insert(x);}
            else if let Some(a)=start.take()&&(min..=max).contains(&(x-a)){
                if let Some(b)=out.iter_mut().find(|b|(1..=3).contains(&(y-b[3]))&&b[1].abs_diff(a)<=3&&b[2].abs_diff(x)<=3){b[3]=y}
                else{out.push([y,a,x,y]);if out.len()>4000{return None}}
            }
        }
    }Some(out)
}
pub fn raster(mut bytes:&[u8])->Option<J>{
    let mut nums=vec![];
    while nums.len()<4{
        bytes=bytes.trim_ascii_start();
        if bytes.starts_with(b"#"){bytes=bytes.get(bytes.iter().position(|x|*x==10)?..)?;continue}
        let end=bytes.iter().position(u8::is_ascii_whitespace)?;
        nums.push(std::str::from_utf8(&bytes[..end]).ok()?);bytes=&bytes[end..];
    }
    let (w,h)=(nums[1].parse::<usize>().ok()?,nums[2].parse::<usize>().ok()?);
    if nums[0]!="P5"||nums[3].parse::<usize>().ok()?>255||w==0||h==0||w.checked_mul(h)?>4_000_000{return None}
    let px=bytes.get(1..=w*h)?;
    let hs=runs(h,w,12.max((0.06*w as f64) as usize),|y,x|px[y*w+x])?;
    let vs=runs(w,h,10.max((0.08*h as f64) as usize),|x,y|px[y*w+x])?;
    let mut found=Vec::new();
    for &[y,a,b,_] in &hs{
        let side=|x|vs.iter().find(|v|v[0].abs_diff(x)<=3&&v[1]<=y+3&&y<=v[2]+3);
        if let (Some(l),Some(q))=(side(a),side(b)){
            let top=l[1].min(q[1]);let rect=[a,top,b-a,l[2].max(q[2])-top].map(|x|x as f64);
            if !found.iter().any(|&o|same(rect,o,6.)){found.push(rect)}
        }
    }
    let area=w as f64*h as f64;
    let frames=found.iter().copied().filter(|b|b[2]*b[3]>=0.12*area||h>w&&b[2]*b[3]>=0.03*area&&found.iter().any(|o|b!=o&&[0,2,3].iter().all(|&k: &usize|(o[k]-b[k]).abs()<=6.))).collect::<Vec<_>>();
    let boxes=found.iter().filter(|b|!frames.contains(b)&&(frames.len()<2||!frames.iter().any(|&f|within(**b,f)))).count();
    let scale=1600./w as f64;
    let edges=hs.iter().take(120).map(|&[y,a,b,_]|J::from([a,y,b-a].map(|n|r(n as f64*scale)).to_vec())).collect::<Vec<_>>();
    Some(obj!("h_edges"=>hs.len(),"v_edges"=>vs.len(),"boxes"=>boxes,"frames"=>frames.len(),"box_edges"=>edges))
}
pub fn entry(vec:&J,ras:&J,lines:&[J],layout:&J)->J{
    let d=decide(vec,ras,lines,layout);
    let mut geom=obj!();
    if d["diagram"].yes(){
        if vec.truth(){
            for (k,n) in [("shapes",120),("lines",120),("heads",120),("segs",400)]{
                let a=vec[k].arr().iter().filter(|b|k!="shapes"||!layout.arr().iter().any(|q|same(rect(b),rect(q),12.))).take(n).cloned().collect::<Vec<_>>();
                geom.set(k,a)
            }
            geom.set("h",&vec["h"])
        }else{geom.set("box_edges",&ras["box_edges"])}
    }
    obj!("v"=>5,"diagram"=>&d["diagram"],"reason"=>&d["reason"],"f"=>&d["f"],"geom"=>geom)
}

pub fn prompt(entry:&J,lines:&[J])->String{
    let mut out=vec!["Words on the slide (x, y: text):".into()];
    let cmp=|a:&&J,b:&&J|r(a["y"].f()/8.).cmp(&r(b["y"].f()/8.)).then(order(a["x"].f(),b["x"].f()));
    let mut sorted=lines.iter().collect::<Vec<_>>();sorted.sort_by(cmp);
    for l in sorted.into_iter().take(200){out.push(format!("{}, {}: {}",r(l["x"].f()),r(l["y"].f()),l["t"].s()))}
    let geom=&entry["geom"];
    if !geom["shapes"].null(){
        let text=lines.iter().filter(|l|l["t"].truth()).collect::<Vec<_>>();
        let nodes=shape_nodes(&rows(&geom["shapes"]),&text);
        if !nodes.is_empty(){out.push("\nBoxes (id at x, y, width x height: text inside):".into())}
        for (i,(b,ids)) in nodes.iter().enumerate(){
            let [x,y,w,h]=b.map(r);
            let mut words=ids.iter().map(|&k|text[k]).collect::<Vec<_>>();words.sort_by(cmp);
            let words=words.into_iter().map(|l|l["t"].s()).collect::<Vec<_>>().join(" ");
            out.push(format!("N{} at {x}, {y}, {w}x{h}: {words}",i+1))
        }
        let segs=rows(if geom["segs"].null(){&geom["lines"]}else{&geom["segs"]});
        let heads=geom["heads"].arr().iter().map(|p|[p[0].f(),p[1].f()]).collect::<Vec<_>>();
        let edges=links(&segs,&heads,&nodes.into_iter().map(|n|n.0).collect::<Vec<_>>());
        if !edges.is_empty(){
            out.push("\nConnections between boxes:".into());
            for (a,b,arrow) in edges{out.push(format!("N{} {} N{}",a+1,if arrow{"->"}else{"--"},b+1))}
        }else if geom["lines"].truth(){
            let drawn=rows(&geom["lines"]);
            out.push(format!("\n{} drawn lines (ends at x1,y1 -> x2,y2):",drawn.len()));
            for s in drawn.iter().take(60){let [a,b,c,d]=s.map(r);out.push(format!("{a},{b} -> {c},{d}"))}
        }
    }else if geom["box_edges"].truth(){
        out.push(format!("\nThe slide is a picture; {} drawn boxes were found.",entry["f"]["raster_boxes"].i()))
    }
    out.join("\n")
}

