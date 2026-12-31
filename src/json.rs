//! json.loads and json.dumps as Python does them: NaN and Infinity, large integers,
//! UTF-8/16/32 input, key order, the float text of repr() and Unicode output with ", " and ": ".

type PyStr=Vec<u32>;
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    /// The digits as written (with "-"): Python integers have no size limit.
    Int(Box<str>),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Dict(Vec<(String, Value)>),
}

impl Value {
    pub fn int(n: i64) -> Self {
        Value::Int(n.to_string().into())
    }

    pub fn text(s: &str) -> Self {
        Value::Str(s.to_owned())
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(entries) => entries.iter().find(|(k, _)| k==key).map(|e| &e.1),
            _ => None,
        }
    }
}

/// An object in the given order.
pub fn object<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Dict(entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// Bound recursive parsing, copying and destruction on connection threads.
const MAX_DEPTH: usize = 64;

#[derive(Debug, PartialEq)]
pub enum Error {
    /// Not JSON: Python raises ValueError and answers 400.
    Invalid, Surrogate,
    /// Deeper than our parser permits.
    TooDeep,
}

/// json.detect_encoding + bytes.decode(..., "surrogatepass")
fn decode(b: &[u8]) -> Option<PyStr> {
    let wide = |b: &[u8], size: usize, little: bool| -> Option<PyStr> {
        if !b.len().is_multiple_of(size) {
            return None;
        }
        let units = b.chunks(size).map(|c| {
            let fold = |v: u32, &x: &u8| (v << 8) | u32::from(x);
            if little { c.iter().rev().fold(0, fold) } else { c.iter().fold(0, fold) }
        });
        let mut out: PyStr = Vec::with_capacity(b.len() / size);
        if size == 4 {
            for u in units {
                if u > 0x10ffff {
                    return None;
                }
                out.push(u);
            }
        } else {
            let mut units = units.peekable();
            while let Some(u) = units.next() {
                match units.peek() {
                    Some(&low) if (0xd800..0xdc00).contains(&u) && (0xdc00..0xe000).contains(&low) => {
                        units.next();
                        out.push(0x10000 + ((u - 0xd800) << 10) + (low - 0xdc00));
                    }
                    _ => out.push(u),
                }
            }
        }
        Some(out)
    };
    if let Some(rest) = b.strip_prefix(&[0, 0, 0xfe, 0xff]) {
        return wide(rest, 4, false);
    }
    if let Some(rest) = b.strip_prefix(&[0xff, 0xfe, 0, 0]) {
        return wide(rest, 4, true);
    }
    if let Some(rest) = b.strip_prefix(&[0xfe, 0xff]) {
        return wide(rest, 2, false);
    }
    if let Some(rest) = b.strip_prefix(&[0xff, 0xfe]) {
        return wide(rest, 2, true);
    }
    if let Some(rest) = b.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return utf8(rest);
    }
    if b.len() >= 4 {
        if b[0] == 0 {
            return if b[1] != 0 { wide(b, 2, false) } else { wide(b, 4, false) };
        }
        if b[1] == 0 {
            return if b[2] != 0 || b[3] != 0 { wide(b, 2, true) } else { wide(b, 4, true) };
        }
    } else if b.len() == 2 {
        if b[0] == 0 {
            return wide(b, 2, false);
        }
        if b[1] == 0 {
            return wide(b, 2, true);
        }
    }
    utf8(b)
}

/// UTF-8 that also lets encoded surrogates through.
fn utf8(mut b: &[u8]) -> Option<PyStr> {
    let mut out: PyStr = Vec::with_capacity(b.len());
    loop {
        match std::str::from_utf8(b) {
            Ok(s) => {
                out.extend(s.chars().map(u32::from));
                return Some(out);
            }
            Err(e) => {
                let (good, rest) = b.split_at(e.valid_up_to());
                out.extend(std::str::from_utf8(good).ok()?.chars().map(u32::from));
                match rest {
                    [0xed, x @ 0xa0..=0xbf, y @ 0x80..=0xbf, ..] => {
                        out.push(0xd000 | (u32::from(x & 0x3f) << 6) | u32::from(y & 0x3f));
                        b = &rest[3..];
                    }
                    _ => return None,
                }
            }
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
    remaining: usize,
    problem: Option<(usize,&'static str)>,
}

impl Parser<'_> {
    fn fail(&mut self,at:usize,msg:&'static str)->Error{
        self.problem=Some((at,msg));
        Error::Invalid
    }
    fn document(&mut self)->Result<Value,Error>{
        self.space();
        let value=self.value()?;
        self.space();
        if self.i==self.s.len(){Ok(value)}else{Err(self.fail(self.i,"Extra data"))}
    }
    fn delimiter(&mut self,end:u8)->Result<(),Error>{
        let at=self.i;
        if !self.eat(b','){return Err(self.fail(at,"Expecting ',' delimiter"))}
        self.space();
        if self.is(end){
            return Err(self.fail(at,if end==b']'{"Illegal trailing comma before end of array"}else{"Illegal trailing comma before end of object"}))
        }
        Ok(())
    }
    fn peek(&self) -> u32 {
        self.s.get(self.i).copied().unwrap_or(0).into()
    }

    fn is(&self, c: u8) -> bool {
        self.peek() == u32::from(c)
    }

    fn eat(&mut self, c: u8) -> bool {
        let found = self.is(c);
        self.i += usize::from(found);
        found
    }

    fn space(&mut self) {
        while matches!(self.peek(), 9 | 10 | 13 | 32) {
            self.i += 1;
        }
    }

    fn word(&mut self, w: &str) -> bool {
        let found = self.s[self.i..].len() >= w.len() && w.bytes().zip(&self.s[self.i..]).all(|(a, &b)| a == b);
        if found {
            self.i += w.len();
        }
        found
    }

    fn value(&mut self) -> Result<Value, Error> {
        // Bound decoded memory for a very wide JSON object in addition to its byte count.
        self.remaining = self.remaining.checked_sub(1).ok_or(Error::Invalid)?;
        match char::from_u32(self.peek()).unwrap_or('\0') {
            '"' => self.string(),
            '{' => self.nested(Self::dict),
            '[' => self.nested(Self::list),
            '0'..='9' => self.number(),
            _ if self.word("null") => Ok(Value::Null),
            _ if self.word("true") => Ok(Value::Bool(true)),
            _ if self.word("false") => Ok(Value::Bool(false)),
            _ if self.word("NaN") => Ok(Value::Float(f64::NAN)),
            _ if self.word("Infinity") => Ok(Value::Float(f64::INFINITY)),
            _ if self.word("-Infinity") => Ok(Value::Float(f64::NEG_INFINITY)),
            _ => self.number(),
        }
    }

    fn nested(&mut self, read: fn(&mut Self) -> Result<Value, Error>) -> Result<Value, Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        self.i += 1;
        let value = read(self);
        self.depth -= 1;
        value
    }

    fn list(&mut self) -> Result<Value, Error> {
        let mut items = Vec::new();
        self.space();
        if self.eat(b']') {
            return Ok(Value::List(items));
        }
        loop {
            self.space();
            items.push(self.value()?);
            self.space();
            if self.eat(b']') {
                // A body holds up to 180,000 small lists and objects: spare room in each would add up.
                items.shrink_to_fit();
                return Ok(Value::List(items));
            }
            self.delimiter(b']')?;
        }
    }

    /// A repeated key keeps its first position and takes the last value.
    fn dict(&mut self) -> Result<Value, Error> {
        let mut entries: Vec<(String, Value)> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        self.space();
        if self.eat(b'}') {
            return Ok(Value::Dict(entries));
        }
        loop {
            self.space();
            if !self.is(b'"') {
                return Err(self.fail(self.i,"Expecting property name enclosed in double quotes"));
            }
            let Value::Str(key) = self.string()? else { return Err(Error::Invalid) };
            self.space();
            if !self.eat(b':') {
                return Err(self.fail(self.i,"Expecting ':' delimiter"));
            }
            self.space();
            let value = self.value()?;
            // Small dictionaries dominate OCR output. Avoid a second copy
            // of each key until a hash table pays for itself.
            if entries.len()<12 {
                if let Some(pair)=entries.iter_mut().find(|p|p.0==key){
                    pair.1=value;
                }else{entries.push((key,value));}
            }else{
                if seen.is_empty(){
                    seen.extend(entries.iter().enumerate().map(|(i,p)|(p.0.clone(),i)));
                }
                if let Some(&at)=seen.get(&key){entries[at].1=value}
                else{seen.insert(key.clone(),entries.len());entries.push((key,value))}
            }
            self.space();
            if self.eat(b'}') {
                entries.shrink_to_fit();
                return Ok(Value::Dict(entries));
            }
            self.delimiter(b'}')?;
        }
    }

    fn hex4(&self, at: usize) -> Option<u32> {
        let part = self.s.get(at..at + 4)?;
        part.iter().try_fold(0, |v, &c| Some(v * 16 + char::from(c).to_digit(16)?))
    }

    fn string(&mut self) -> Result<Value, Error> {
        let quote=self.i;
        self.i += 1;
        let mut out = String::new();
        loop {
            let Some(&c)=self.s.get(self.i)else{return Err(self.fail(quote,"Unterminated string starting at"))};
            self.i += 1;
            match c {
                34 => return Ok(Value::Str(out)),
                0..32 => return Err(self.fail(self.i-1,"Invalid control character at")),
                92 => {
                    let Some(&e)=self.s.get(self.i)else{return Err(self.fail(quote,"Unterminated string starting at"))};
                    self.i += 1;
                    let u=match char::from_u32(e.into()) {
                        Some('"') => 34,
                        Some('\\') => 92,
                        Some('/') => 47,
                        Some('b') => 8,
                        Some('f') => 12,
                        Some('n') => 10,
                        Some('r') => 13,
                        Some('t') => 9,
                        Some('u') => {
                            let mut u = self.hex4(self.i).ok_or_else(||self.fail(self.i-1,r"Invalid \uXXXX escape"))?;
                            self.i += 4;
                            if (0xd800..0xdc00).contains(&u) && self.s.get(self.i..self.i + 2) == Some(&[92, 117]) {
                                let low = self.hex4(self.i + 2).ok_or(Error::Invalid)?;
                                if (0xdc00..0xe000).contains(&low) {
                                    u = 0x10000 + ((u - 0xd800) << 10) + (low - 0xdc00);
                                    self.i += 6;
                                }
                            }
                            u
                        }
                        _ => return Err(self.fail(self.i-2,r"Invalid \escape")),
                    };
                    out.push(char::from_u32(u).ok_or(Error::Surrogate)?);
                }
                _ => {
                    let start=self.i-1;
                    while self.i<self.s.len() && !matches!(self.s[self.i],0..=31|34|92) {self.i+=1}
                    out.push_str(std::str::from_utf8(&self.s[start..self.i]).map_err(|_|Error::Invalid)?);
                }
            }
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while (48..=57).contains(&self.peek()) {
            self.i += 1;
        }
        self.i - start
    }

    fn number(&mut self) -> Result<Value, Error> {
        let start = self.i;
        self.eat(b'-');
        if !self.eat(b'0') && self.digits() == 0 {
            return Err(self.fail(start,"Expecting value"));
        }
        let mut float = false;
        let mark = self.i;
        if self.eat(b'.') {
            if self.digits() > 0 {
                float = true;
            } else {
                self.i = mark;
            }
        }
        let mark = self.i;
        if self.eat(b'e') || self.eat(b'E') {
            if !self.eat(b'-') {
                self.eat(b'+');
            }
            if self.digits() > 0 {
                float = true;
            } else {
                self.i = mark;
            }
        }
        let text=std::str::from_utf8(&self.s[start..self.i]).map_err(|_|Error::Invalid)?;
        if float {
            text.parse().map(Value::Float).map_err(|_| Error::Invalid)
        } else if text.trim_start_matches('-').len() > 4300 {
            Err(Error::Invalid) // Python's limit for int from text: a ValueError
        } else {
            Ok(if text=="-0"{Value::int(0)}else{Value::Int(text.into())})
        }
    }
}

/// json.loads(bytes)
pub fn loads(bytes: &[u8]) -> Result<Value, Error> {
    loads_limit(bytes,500_000)
}
pub fn loads_limit(bytes:&[u8],remaining:usize)->Result<Value,Error>{
    let converted;
    let s=if bytes.starts_with(&[0xff,0xfe]) || bytes.starts_with(&[0xfe,0xff]) ||
        bytes.iter().take(2).any(|&x|x==0) {
        converted=decode(bytes).ok_or(Error::Invalid)?.into_iter().map(char::from_u32)
            .collect::<Option<String>>().ok_or(Error::Surrogate)?;
        converted.as_bytes()
    } else {bytes.strip_prefix(&[239,187,191]).unwrap_or(bytes)};
    Parser{s,i:0,depth:0,remaining,problem:None}.document()
}

/// Canvas errors are shown directly in the editor. Python counts code
/// points in the decoded document, including line breaks.
pub fn canvas_document(text:&str)->Result<Value,String>{
    let mut p=Parser{s:text.as_bytes(),i:0,depth:0,remaining:500_000,problem:None};
    p.document().map_err(|_|{
        let Some((i,msg))=p.problem else{return "invalid or excessive canvas JSON".into()};
        let prefix=&text[..text.floor_char_boundary(i)];
        let line=1+prefix.matches('\n').count();
        let col=1+prefix.rsplit('\n').next().unwrap_or_default().chars().count();
        format!("{msg}: line {line} column {col} (char {})",prefix.chars().count())
    })
}

macro_rules! convert {($t:ty,$f:expr)=>{impl From<$t> for Value{fn from(x:$t)->Self{($f)(x)}}}}
convert!(&str,Value::text);
convert!(String,Value::Str);
convert!(bool,Value::Bool);
convert!(usize,|x|Value::int(x as i64));
convert!(i32,|x|Value::int(x as i64));
convert!(i64,Value::int);
convert!(f64,Value::Float);
convert!(&Value,Value::clone);
impl<T:Into<Value>> From<Vec<T>> for Value{fn from(x:Vec<T>)->Self{Self::List(x.into_iter().map(Into::into).collect())}}
impl<T:Into<Value>> From<Option<T>> for Value{fn from(x:Option<T>)->Self{x.map_or(Self::Null,Into::into)}}
impl std::ops::Index<&str> for Value{type Output=Self;fn index(&self,k:&str)->&Self{self.get(k).unwrap_or(&Self::Null)}}
impl std::ops::Index<usize> for Value{type Output=Self;fn index(&self,k:usize)->&Self{self.arr().get(k).unwrap_or(&Self::Null)}}
impl Value{
pub fn arr(&self)->&[Self]{if let Self::List(x)=self{x}else{&[]}}
pub fn fields(&self)->&[(String,Self)]{if let Self::Dict(x)=self{x}else{&[]}}
pub fn set(&mut self,k:&str,x:impl Into<Self>){if let Self::Dict(v)=self{if let Some(e)=v.iter_mut().find(|e|e.0==k){e.1=x.into()}else{v.push((k.into(),x.into()))}}}
pub fn s(&self)->&str{match self {Self::Str(x)=>x,_=>""}}
pub fn integer(&self)->Option<i64>{if let Self::Int(x)=self{x.parse().ok()}else{None}}
pub fn i(&self)->i64{self.integer().unwrap_or(0)}
pub fn f(&self)->f64{
    match self {
        Self::Float(x)=>*x,
        Self::Int(s)=>s.parse::<f64>().unwrap_or_default(),
        _=>0.,
    }
}
pub fn yes(&self)->bool{matches!(self,Self::Bool(true))}
pub fn null(&self)->bool{matches!(self,Self::Null)}
pub fn within(&self,min:i64,max:i64)->bool{self.integer().is_some_and(|n|(min..=max).contains(&n))}
}
pub fn float_repr(f: f64) -> String {
    if f.is_nan() { return "nan".into(); }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let mut sci = format!("{f:e}");
    // Of two shortest texts that are equally near, Python takes the correctly rounded one (half to even).
    let count =
        sci.split('e').next().unwrap_or("").bytes().filter(u8::is_ascii_digit).count();
    let rounded = format!("{f:.*e}", count.saturating_sub(1));
    if rounded != sci && rounded.parse() == Ok(f) { sci = rounded; }
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (sign, mantissa) =
        mantissa.strip_prefix('-').map_or(("", mantissa), |m| ("-", m));
    let digits: String = mantissa.chars().filter(|&c| c != '.').collect();
    let n = digits.len() as i32;
    let body =
        if !(-4..16).contains(&exp) {
            let head = &digits[..1];
            let tail =
                if n > 1 {
                    format!(".{}", &digits[1..])
                } else { String::new() };
            format!("{head}{tail}e{}{:02}", if exp < 0 { '-' } else { '+' },
                exp.abs())
        } else if exp < 0 {
            format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
        } else if n <= exp + 1 {
            format!("{digits}{}.0", "0".repeat((exp + 1 - n) as usize))
        } else {
            format!("{}.{}", &digits[..(exp + 1) as usize],
                &digits[(exp + 1) as usize..])
        };
    format!("{sign}{body}")
}
pub fn quote(s:&str)->String{
 let mut out=String::new();
 quote_into(s,&mut out);
 out
}
fn quote_into(s:&str,out:&mut String){
 out.push('"');
 for c in s.chars(){match c{
 '"' => out.push_str("\\\""), '\\'=>out.push_str("\\\\"),
 '\n'=>out.push_str("\\n"),'\r'=>out.push_str("\\r"),'\t'=>out.push_str("\\t"),'\x08'=>out.push_str("\\b"),'\x0c'=>out.push_str("\\f"),
 '\0'..='\x1f'=>write!(out,"\\u{:04x}",c as u32).unwrap(), _=>out.push(c)
 }}
 out.push('"');
}
pub fn encode(v:&Value,sort:bool,indent:Option<usize>,compact:bool)->String{
 let sub=|v:&Value|encode(v,sort,indent.map(|n|n+2),compact);
 let wrap=|l:char,a:Vec<String>,r:char|{
 if let Some(i)=indent && !a.is_empty(){let p=" ".repeat(i);return format!("{l}\n{p}  {}\n{p}{r}",a.join(&format!(",\n{p}  ")))}
 format!("{l}{}{r}",a.join(if compact{","}else{", "}))};
 match v{
 Value::Null=>"null".into(),Value::Bool(x)=>x.to_string(),Value::Int(x)=>x.to_string(),
 Value::Float(x) if x.is_nan()=>"NaN".into(),Value::Float(x) if x.is_infinite()=>if *x>0.{"Infinity"}else{"-Infinity"}.into(),Value::Float(x)=>float_repr(*x),Value::Str(s)=>quote(s),
 Value::List(a)=>wrap('[',a.iter().map(sub).collect(),']'),
 Value::Dict(a)=>{let mut a=a.iter().collect::<Vec<_>>();if sort{a.sort_by_key(|e|&e.0)}
 wrap('{',a.into_iter().map(|(k,x)|format!("{}{}{}",quote(k),if compact{":"}else{": "},sub(x))).collect(),'}')}
 }}
pub fn compact(v:&Value)->String {
    fn append(v:&Value,out:&mut String) {
        match v {
            Value::Str(s)=>quote_into(s,out),
            Value::List(items)=>{
                out.push('[');
                for (i,item) in items.iter().enumerate() {
                    if i>0 { out.push(',') }
                    append(item,out);
                }
                out.push(']');
            }
            Value::Dict(items)=>{
                out.push('{');
                for (i,(key,item)) in items.iter().enumerate() {
                    if i>0 { out.push(',') }
                    quote_into(key,out);
                    out.push(':');
                    append(item,out);
                }
                out.push('}');
            }
            _=>out.push_str(&encode(v,false,None,true)),
        }
    }
    let mut out=String::with_capacity(v.wire_len());
    append(v,&mut out);
    out
}
impl Value{
 pub fn truth(&self)->bool{match self{Self::Null=>false,Self::Bool(x)=>*x,Self::Int(n)=>n.as_ref()!="0",Self::Float(n)=>*n!=0.,Self::Str(x)=>!x.is_empty(),Self::Dict(x)=>!x.is_empty(),Self::List(x)=>!x.is_empty()}}
}

impl Value {
    pub fn wire_len(&self)->usize {
        fn quoted(s:&str)->usize {
            2+s.bytes().map(|x|match x {
                8|9|10|12|13|34|92=>2,0..=31=>6,_=>1
            }).sum::<usize>()
        }
        match self {
            Self::Dict(m)=>2+m.len().saturating_sub(1)+m.iter().map(|(k,v)|quoted(k)+1+v.wire_len()).sum::<usize>(),
            Self::List(a)=>2+a.len().saturating_sub(1)+a.iter().map(Self::wire_len).sum::<usize>(),
            Self::Int(n)=>n.len(),Self::Str(s)=>quoted(s),
            _=>encode(self,false,None,true).len()
        }
    }
    pub fn heap(&self)->usize {
        match self {
            Self::Dict(m)=>m.capacity()*size_of::<(String,Value)>()+
                m.iter().map(|(k,v)|k.capacity()+v.heap()).sum::<usize>(),
            Self::List(a)=>a.capacity()*size_of::<Value>()+a.iter().map(Value::heap).sum::<usize>(),
            Self::Int(n)=>n.len(),
            Self::Str(s)=>s.capacity(),
            _=>0,
        }
    }
}
impl Value {
    pub fn remove(&mut self,key:&str){if let Self::Dict(m)=self{m.retain(|x|x.0!=key)}}
    pub fn field_mut(&mut self,key:&str)->Option<&mut Self>{
        if let Self::Dict(m)=self {m.iter_mut().find(|x|x.0==key).map(|x|&mut x.1)}else{None}
    }
    pub fn array_mut(&mut self,key:&str)->&mut Vec<Self>{
        if !matches!(self[key],Self::List(_)){self.set(key,Self::List(vec![]))}
        let Some(Self::List(a))=self.field_mut(key) else{unreachable!()};a
    }
}
