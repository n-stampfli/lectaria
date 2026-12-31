use super::*;
use Token as T;

fn trim(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}
fn cols(s: &str) -> usize {
    let mut n = 0;
    for b in s.bytes() {
        match b { 32 => n += 1, 9 => n += 4 - n % 4, _ => break, }
    }
    n
}
pub fn fence(s: &str) -> Option<(&str, &str)> {
    let t = s.trim_start_matches(' ');
    if s.len() - t.len() > 3 || !t.starts_with(['`', '~']) { return None }
    let n = t.bytes().take_while(|&b| b == t.as_bytes()[0]).count();
    (n >= 3).then(|| t.split_at(n))
}
fn valid_fence(s: &str) -> bool {
    fence(s).is_some_and(|(m, x)| !m.starts_with('`') || !x.contains('`'))
}
fn hr(s: &str) -> Option<String> {
    let c = s.chars().next()?;
    if !"-*_".contains(c) || !s.chars().all(|a| a == c || " \t".contains(a)) {
        return None
    }
    let n = s.matches(c).count();
    (n >= 3).then(|| c.to_string().repeat(n + 1))
}
pub fn heading(s: &str) -> Option<(usize, &str)> {
    let x = s.trim_start_matches('#');
    let n = s.len() - x.len();
    if !(1..=6).contains(&n) || !x.is_empty() && !x.starts_with([' ', '\t']) {
        return None
    }
    let y = x.trim_end_matches([' ', '\t']);
    let z = y.trim_end_matches('#');
    Some((n,
            if z.ends_with([' ', '\t']) { z } else { y }.trim_matches(space)))
}
fn marker(s: &str) -> Option<(&str, &str, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    if n > 9 || s.len() <= n ||
            !if n == 0 {
                    b"+*-".contains(&s.as_bytes()[0])
                } else { b".)".contains(&s.as_bytes()[n]) } {
        return None
    }
    let rest = &s[n + 1..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) { return None }
    Some((&s[..n], &s[n..n + 1], rest))
}
fn cells(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cell = String::new();
    for c in s.trim_matches(space).chars() {
        if c == '|' {
            if cell.ends_with('\\') {
                cell.pop();
                cell.push(c)
            } else { out.push(std::mem::take(&mut cell)) }
        } else { cell.push(c) }
    }
    if !cell.is_empty() { out.push(cell) }
    if out.first().is_some_and(String::is_empty) { out.remove(0); }
    out
}
fn table(a: &str, b: &str) -> Option<(Vec<String>, Vec<&'static str>)> {
    let s = trim(b);
    if !a.contains('|') || cols(b) > 3 || s.len() < 2 || s.starts_with("- ")
                || s.starts_with("-\t") ||
            !s.bytes().all(|b| b"-:| \t".contains(&b)) {
        return None
    }
    let mut aligns = vec![];
    for x in cells(s) {
        let x = x.trim();
        let rest = x.strip_prefix(':').unwrap_or(x);
        let rest = rest.strip_suffix(':').unwrap_or(rest);
        if rest.is_empty() || !rest.bytes().all(|b| b == b'-') { return None }
        aligns.push(match (x.starts_with(':'), x.ends_with(':')) {
                (true, true) => "center",
                (true, _) => "left",
                (_, true) => "right",
                _ => "",
            })
    }
    let a = cells(a);
    (!a.is_empty() && a.len() == aligns.len()).then_some((a, aligns))
}
fn row(out: &mut Vec<T>, a: usize, l: usize, head: bool, cells: Vec<String>,
    align: &[&str]) -> Result<()> {
    if (out.len() + align.len() * 3) * size_of::<T>() > BLOCK_BYTES { return Err(LIMIT) }
    out.push(T::new("tr_open", "tr", 1).at(l, a, a + 1));
    for (i, &style) in align.iter().enumerate() {
        let (s, e, tag) =
            if head {
                ("th_open", "th_close", "th")
            } else { ("td_open", "td_close", "td") };
        let mut t = T::new(s, tag, 1).at(l + 1, 0, 0);
        if !style.is_empty() {
            t.attrs.set("style", format!("text-align:{style}"))
        }
        out.push(t);
        out.push(T::new("inline", "",
                        0).at(l + 2, a,
                    a +
                        1).body(cells.get(i).map_or("",
                    |s| s.trim_matches(space))));
        out.push(T::new(e, tag, -1).at(l + 1, 0, 0))
    }
    out.push(T::new("tr_close", "tr", -1).at(l, 0, 0));
    Ok(())
}
fn paragraph(out: &mut Vec<T>, l: usize, a: usize, b: usize, text: &str,
    markup: &str, setext: bool) {
    let (open, tag, close) =
        if markup.is_empty() {
            ("paragraph_open", "p".to_string(), "paragraph_close")
        } else {
            let n =
                if setext {
                    if markup == "=" { 1 } else { 2 }
                } else { markup.len() };
            ("heading_open", format!("h{n}"), "heading_close")
        };
    out.push(T::new(open, &tag, 1).at(l, a, b).mark(markup));
    out.push(T::new("inline", "",
                    0).at(l + 1, a, b - usize::from(setext)).body(text));
    out.push(T::new(close, &tag, -1).at(l, 0, 0).mark(markup));
}

// StateBlock keeps the byte position and visual column separately. A list
// adjusts the first line's shift. A quote rebases each marked line and marks
// its lazy continuations with a negative column until the nested parse ends.
#[derive(Clone, Copy)]
struct Line<'a> {
    raw: &'a str,
    shift: usize,
    column: i32,
    base: i32,
}
fn whitespace(s: &str, initial: i32, base: i32) -> (usize, i32) {
    let mut col = initial;
    let mut n = 0;
    for c in s.bytes() {
        match c {
            b' ' => col += 1,
            b'\t' => col += 4 - (col + base).rem_euclid(4),
            _ => break,
        }
        n += 1;
    }
    (n, col)
}
impl<'a> Line<'a> {
    fn new(raw: &'a str) -> Self {
        let (shift,column) = whitespace(raw,0,0);
        Self {raw,shift,column,base:0}
    }
    fn text(self) -> &'a str { self.raw[self.shift..].trim_end_matches('\n') }
    fn empty(self) -> bool { self.text().is_empty() }
    fn quoted(self) -> Self {
        let mut raw = &self.raw[self.shift+1..];
        let mut initial = self.column + 1;
        let pad = raw.starts_with([' ','\t']);
        let adjust = raw.starts_with('\t') && (self.base + initial) % 4 != 3;
        if pad && !adjust {
            raw = &raw[1..];
            initial += 1;
        }
        let (shift,col) = whitespace(raw,initial,self.base + i32::from(adjust));
        Self {raw,shift,column:col-initial,base:self.column+1+i32::from(pad)}
    }
    fn append(self,out:&mut String, indent:i32, lf:bool) {
        let mut col = 0;
        let mut pos = 0;
        let s = if lf {self.raw} else {self.raw.trim_end_matches('\n')};
        while col < indent && pos < s.len() {
            match s.as_bytes()[pos] {
                b'\t' => col += 4 - (col+self.base)%4,
                b' ' => col += 1,
                _ if pos < self.shift => col += 1,
                _ => break,
            }
            pos += 1;
        }
        if col>indent { out.push_str(&" ".repeat((col-indent) as usize)) }
        out.push_str(&s[pos..]);
    }
}
const BLOCK_BYTES: usize = 32 << 20;
const BATCH: usize = 256 << 10;
pub(super) type Visitor<'a> = dyn FnMut(Vec<T>)->Result<()> + 'a;

#[derive(Default)]
pub(super) struct Plan {
    // Block references and whole-list properties may be determined later
    // than the first batch in which they are used.
    lists: HashMap<usize,(bool,bool)>,
    pub(super) replay:bool,
}
#[derive(Clone, Copy)]
struct Context {
    indent: i32,
    parent_list: i32,
    level: usize,
    end: usize,
    max: usize,
    saved: usize,
}
struct Parser<'a,'b> {
    lines: Vec<Line<'a>>,
    out: &'b mut Vec<T>,
    refs: &'b mut Refs,
    plan: &'b mut Plan,
    visit: Option<&'b mut Visitor<'b>>,
}
impl<'a> Parser<'a,'_> {
    fn flush(&mut self)->Result<()> {
        if crate::wire::disconnected(){return Err("client disconnected")}
        if let Some(visit)=&mut self.visit && !self.out.is_empty() {
            if self.plan.replay {visit(std::mem::take(self.out))?}
            else {self.out.clear()}
        }
        Ok(())
    }
    fn full(&self)->bool {self.visit.is_some() && self.out.len()*size_of::<T>() >= BATCH}

    fn get(&self,a:usize,b:usize,indent:i32,lf:bool)->String {
        let mut out=String::new();
        for (i,line) in self.lines.iter().enumerate().take(b).skip(a) { line.append(&mut out,indent,i+1<b || lf) }
        out
    }
    fn empty(&self,i:usize)->bool { self.lines.get(i).is_none_or(|x| x.empty()) }
    fn interrupts(&self,i:usize,c:Context,para:bool)->bool {
        let line=self.lines[i];
        let s=line.text();
        if line.column>=c.indent+4 { return false }
        if valid_fence(s) || s.starts_with('>') || hr(s).is_some() || heading(s).is_some() {return true}
        if c.parent_list>=0 && line.column>=c.parent_list+4 && line.column<c.indent {return false}
        marker(s).is_some_and(|(n,_,rest)| !para || line.column<c.indent ||
            (!trim(rest).is_empty() && (n.is_empty() || n.parse()==Ok(1))))
    }
    fn table_at(&self,i:usize,c:Context) -> Option<(Vec<String>,Vec<&'static str>)> {
        if i+1>=c.end || self.lines[i].column>=c.indent+4 { return None }
        let next=self.lines[i+1];
        if !(c.indent..c.indent+4).contains(&next.column) { return None }
        table(self.lines[i].text(),next.text())
    }
    fn quote(&mut self,a:usize,c:Context)->Result<usize> {
        let mut i=a;
        let mut last_empty=false;
        let mut old=vec![];
        let mut max=c.max;
        while i<c.end {
            let line=self.lines[i];
            if line.empty() {break}
            // All enclosing quotes keep their undo records until the
            // recursive parse returns. Charge the whole stack together.
            if c.saved+(old.len()+1)*size_of::<Line>() > BLOCK_BYTES {
                return Err(LIMIT)
            }
            if line.column>=c.indent && line.text().starts_with('>') {
                self.lines[i]=line.quoted();
                last_empty=self.lines[i].empty();
            } else if last_empty {break}
            else if self.interrupts(i,c,false) {
                max=i;
                if c.indent!=0 {
                    old.push(line);
                    self.lines[i].column-=c.indent;
                }
                break
            } else { self.lines[i].column = -1; }
            old.push(line);
            i+=1;
        }
        let k=self.out.len();
        self.out.push(T::new("blockquote_open","blockquote",1).at(c.level,a,i).mark(">"));
        let saved=c.saved+old.len()*size_of::<Line>();
        let (end,_)=self.tokenize(a,Context{level:c.level+1,indent:0,end:i,max,saved,..c})?;
        self.out[k].map=Some([a,end]);
        self.out.push(T::new("blockquote_close","blockquote",-1).at(c.level,0,0).mark(">"));
        self.lines[a..a+old.len()].copy_from_slice(&old);
        Ok(end)
    }
    fn list(&mut self,a:usize,c:Context,num:&str,m:&str)->Result<usize> {
        let l=c.level;
        let (op,tag,cl)=if num.is_empty() {("bullet_list_open","ul","bullet_list_close")}
            else {("ordered_list_open","ol","ordered_list_close")};
        let mut first=self.out.len();
        let mut open=T::new(op,tag,1).mark(m).at(l,a,a+1);
        if let Ok(n)=num.parse::<i64>() && n!=1 {open.attrs.set("start",n)}
        self.out.push(open);
        let mut i=a;
        let mut tight=true;
        let mut tasks=false;
        let mut split=false;
        let mut prev_empty=false;
        while i<c.end {
            let line=self.lines[i];
            let Some((number,mark,rest))=marker(line.text()) else {break};
            if mark!=m || line.column<c.indent || line.column>=c.indent+4 || hr(line.text()).is_some(){break}
            // Only split between complete items of an outermost list.
            if i>a && l==0 && self.full() {
                split=true;
                let mut opener=self.out[first].clone();
                self.prepare_items(first,a,&mut tasks);
                self.flush()?;
                opener.hidden=true;
                self.out.push(opener);
                first=0;
            }
            let k=self.out.len();
            let mut item=T::new("list_item_open","li",1).mark(m).at(l+1,i,i+1);
            item.info=number.into();
            self.out.push(item);
            let width=number.len()+1;
            let initial=line.column+width as i32;
            let (n,col)=whitespace(rest,initial,line.base);
            let empty=rest.len()==n;
            let indent=if empty || col>initial+4 {initial+1} else {col};
            self.lines[i].column=col;
            self.lines[i].shift+=width+n;
            let (next,child_tight)=if empty && self.empty(i+1) {
                ((i+2).min(c.end),true)
            } else {
                self.tokenize(i,Context{indent,parent_list:c.indent,level:l+2,..c})?
            };
            tight &= child_tight && !prev_empty;
            prev_empty=next>i+1 && self.empty(next-1);
            self.lines[i]=line;
            self.out[k].map=Some([i,next]);
            self.out.push(T::new("list_item_close","li",-1).mark(m).at(l+1,0,0));
            i=next;
            self.check()?;
        }
        if split {
            self.prepare_items(first,a,&mut tasks);
            if !self.plan.replay {self.plan.lists.insert(a,(tight,tasks));}
        }
        self.out[first].map=Some([a,i]);
        if tight {
            for t in &mut self.out[first..] {
                if t.level==l+2 && t.tag=="p" { t.hidden=true }
            }
        }
        self.out.push(T::new(cl,tag,-1).mark(m).at(l,0,0));
        Ok(i)
    }

    fn prepare_items(&mut self,first:usize,line:usize,tasks:&mut bool) {
        let slice=&mut self.out[first..];
        if let Some(&(tight,has_task))=self.plan.lists.get(&line) {
            if tight {
                for t in &mut *slice {
                    if t.level==2 && t.tag=="p" {t.hidden=true}
                }
            }
            if has_task {slice[0].attrs.set("class","contains-task-list")}
        } else {
            *tasks |= slice.windows(3).any(|w|w[0].kind=="list_item_open" &&
                w[0].level==1 && w[1].kind=="paragraph_open" && task_marker(&w[2].content).is_some());
        }
    }
    fn check(&self)->Result<()> {
        if self.out.len()*size_of::<T>()>BLOCK_BYTES {Err(LIMIT)} else {Ok(())}
    }
    fn tokenize(&mut self,mut i:usize,c:Context)->Result<(usize,bool)> {
        let mut tight=true;
        let mut blanks=false;
        while i<c.end {
            while i<c.max && self.empty(i) {i+=1}
            if i>=c.end || self.lines[i].column<c.indent {break}
            if c.level>=20 {return Ok((c.end,tight))}
            self.check()?;
            if c.level==0 && self.full() {self.flush()?}
            let next=self.one(i,c)?;
            if next<=i {return Err(LIMIT)}
            i=next;
            tight = !blanks;
            if i<=c.end && self.empty(i-1) {blanks=true}
            if i<c.end && self.empty(i) {blanks=true;i+=1}
        }
        Ok((i,tight))
    }
    fn one(&mut self,a:usize,c:Context)->Result<usize> {
        let l=c.level;
        let src=self.lines[a];
        let s=src.text();
        let mut i=a+1;
        if let Some((head,align))=self.table_at(a,c) {
            i+=1;
            while i<c.end && (c.indent..c.indent+4).contains(&self.lines[i].column)
                && !self.lines[i].text().trim_matches(space).is_empty() && !self.interrupts(i,c,false) {i+=1}

            // Even an empty cell emits at least <td></td>. Refuse
            // impossible output sizes before expanding ragged rows.
            if (i-a-2)*align.len()*9 > 32<<20 {return Err(LIMIT)}
            self.out.push(T::new("table_open","table",1).at(l,a,i));
            self.out.push(T::new("thead_open","thead",1).at(l+1,a,a+1));
            row(self.out,a,l+2,true,head,&align)?;
            self.out.push(T::new("thead_close","thead",-1).at(l+1,0,0));
            if i>a+2 {
                self.out.push(T::new("tbody_open","tbody",1).at(l+1,a+2,i));
                for j in a+2..i {if l==0 && self.full() {self.flush()?} row(self.out,j,l+2,false,cells(self.lines[j].text()),&align)?}
                self.out.push(T::new("tbody_close","tbody",-1).at(l+1,0,0));
            }
            self.out.push(T::new("table_close","table",-1).at(l,0,0));
            return Ok(i)
        }
        if src.column>=c.indent+4 {
            let mut last=i;
            while i<c.end {
                if !self.empty(i) {
                    if self.lines[i].column<c.indent+4 {break}
                    last=i+1;
                }
                i+=1;
            }
            let mut t=T::new("code_block","code",0).at(l,a,last);
            t.content=self.get(a,last,c.indent+4,false);
            t.content.push('\n');
            self.out.push(t);
            return Ok(last)
        }
        if let Some((m,info))=fence(s) && valid_fence(s) {
            let mut closed=false;
            while i<c.end {
                let line=self.lines[i];
                if line.empty() && !line.raw.ends_with('\n') {break}
                if !line.empty() && line.column<c.indent {break}
                if line.column<c.indent+4 && fence(line.text()).is_some_and(|(x,r)| x.starts_with(m) && trim(r).is_empty()) {
                    closed=true;break
                }
                i+=1;
            }
            let b=i+usize::from(closed);
            let mut t=T::new("fence","code",0).mark(m).at(l,a,b);
            t.content=self.get(a+1,i,src.column,true);
            t.info=info.into();
            self.out.push(t);
            return Ok(b)
        }
        if s.starts_with('>') {return self.quote(a,c)}
        if let Some(m)=hr(s) {
            self.out.push(T::new("hr","hr",0).at(l,a,i).mark(&m));
            return Ok(i)
        }
        if let Some((num,m,_))=marker(s) {return self.list(a,c,num,m)}
        if s.starts_with('[') && !s.starts_with("[[") {
            let mut j=i;
            // A following definition normally cannot belong to this one.
            // Keep lookahead for a destination or title split across lines.
            let mut length=s.len();
            let mut open=s.contains(['\'','"','(']);
            while j<c.max && !self.empty(j) {
                let next=self.lines[j];
                if next.column>=0 && (self.interrupts(j,c,false) ||
                    self.table_at(j,Context{end:c.max,..c}).is_some()) {break}
                if next.text().starts_with('[') && !open && j>i {break}
                if length>65536 {break}
                length+=next.raw.len();
                open|=next.text().contains(['\'','"','(']);
                j+=1;
            }
            let raw=self.get(a,j,c.indent,false);
            if let Some((label,href,title,used))=inline::reference(raw.trim_matches(space)) {
                if !self.plan.replay {
                    if self.refs.len()*size_of::<(String,String,String)>()>7<<20 {return Err(LIMIT)}
                    self.refs.entry(label).or_insert((href,title));
                }
                return Ok(a+used)
            }
        }
        if let Some((n,text))=heading(s) {
            paragraph(self.out,l,a,i,text,&"#".repeat(n),false);
            return Ok(i)
        }
        let mut underline="";
        while i<c.max && !self.empty(i) {
            let line=self.lines[i];
            let t=line.text();
            if line.column<c.indent+4 && line.column>=0 {
                if i<c.end && line.column>=c.indent && t.starts_with(['-','=']) &&
                    t.trim_end_matches([' ','\t']).bytes().all(|b|b==t.as_bytes()[0]) {
                    underline=&t[..1];break
                }
                if self.interrupts(i,c,true) || self.table_at(i,Context{end:c.max,..c}).is_some() {break}
            }
            i+=1;
        }
        let text=self.get(a,i,c.indent,false);
        if !underline.is_empty(){i+=1}
        paragraph(self.out,l,a,i,text.trim_matches(space),underline,!underline.is_empty());
        Ok(i)
    }
}
pub(super) fn parse<'b>(src:&str,out:&'b mut Vec<T>,refs:&'b mut Refs,plan:&'b mut Plan,visit:Option<&'b mut Visitor<'b>>)->Result<()> {
    let n=src.bytes().filter(|&b|b==10).count()+1;
    if n*size_of::<Line>()>48<<20 {return Err(LIMIT)}
    let mut lines=Vec::with_capacity(n);
    lines.extend(src.split_inclusive('\n').map(Line::new));
    if !src.ends_with('\n') && lines.last().is_some_and(|x|x.empty()) {lines.pop();}
    let end=lines.len();
    let mut parser=Parser{lines,out,refs,plan,visit};
    parser.tokenize(0,Context{end,max:end,saved:0,level:0,indent:0,parent_list:-1})?;
    parser.flush()
}
