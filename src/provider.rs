//! Private AI settings. Secrets are kept out of App's public configuration.
use crate::{J,writer::{err,Outcome,Response},outbound,text::{fold,space,decimal},disk};
use std::{path::Path,fmt::Write,sync::Mutex};
const LOCAL:&str="http://localhost:11434";
const API:&str="https://api.groq.com/openai/v1";

pub fn ascii(v:&J,indent:Option<usize>)->String{
    let s=crate::json::encode(v,false,indent,false);
    let mut out=String::new();
    for u in s.encode_utf16(){
        if u<127{out.push(u as u8 as char)}else{write!(&mut out,"\\u{u:04x}").unwrap()}
    }
    out
}
fn chat_url(base:&str)->String{
    let b=base.trim_end_matches('/');
    if b.ends_with("/chat/completions"){return b.into()}
    let tail=b.rsplit('/').next().unwrap_or("").trim_end_matches("beta");
    let version=tail.strip_prefix('v').is_some_and(|a|!a.is_empty()&&a.chars().all(|c|decimal(c).is_some()));
    format!("{b}{}/chat/completions",if version||b.ends_with("/openai"){""}else{"/v1"})
}
#[derive(Clone)]
pub struct Config{
    data:J,runner:String,env:String,env_target:Option<String>,saved:bool
}
fn api_target(d:&J)->&str{if d["url"].truth(){d["url"].s()}else{API}}
fn provider(s:&str)->bool{matches!(s,"none"|"local"|"api"|"runner")}
fn field(c:&str)->&str{c.trim_matches(space)}
pub struct Providers(Mutex<Config>,Option<std::path::PathBuf>);
impl Providers{
    pub fn new(cfg:&J)->Self{
        let mut d=obj!("provider"=>"none","url"=>"","model"=>"","key"=>"");
        let mut saved=false;
        // Follow administrator links once. Future saves use this pinned name
        // and the no-follow directory walk in disk::secret.
        let path=cfg["settings"].truth().then(||{
            let p=Path::new(cfg["settings"].s()).with_file_name("ai.json");
            crate::vault::realpath(&p)
        });
        if let Some(p)=&path{
            let read=||->Option<J>{
                use std::io::Read;
                if !crate::preferences::outside(cfg,p){return None}
                let f=crate::vault::checked_open(p.parent()?,p).ok()?;
                if !f.metadata().ok()?.is_file(){return None}
                let mut bytes=vec![];
                f.take(512*1024+1).read_to_end(&mut bytes).ok()?;
                if bytes.len()>512*1024{return None}
                crate::loads(&bytes).ok().filter(|x|provider(x["provider"].s()))
            };
            if let Some(x)=read(){
                saved=true;
                for k in ["provider","url","model","key"]{d.set(k,x[k].s())}
            }else if !matches!(p.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound){
                eprintln!("notes-app: could not read ai.json, AI disabled")
            }
        }
        let env_target=(d["provider"].s()=="api").then(||api_target(&d).to_owned());
        Self(Mutex::new(Config{data:d,runner:cfg["runner_url"].s().into(),env:std::env::var("NOTES_APP_AI_KEY").unwrap_or_default(),env_target,saved}),path)
    }
    pub fn get(&self)->Config{self.0.lock().unwrap_or_else(|e|e.into_inner()).clone()}
    pub fn handle(&self,cfg:&J,route:&str,b:&J)->Outcome{
        let work=||->Outcome{
            let mut state=self.0.lock().unwrap_or_else(|e|e.into_inner());
            let mut trial=state.clone();
            let p=b["provider"].s();
            if !provider(p){return Err(err(400,"provider must be none, local, api or runner"))}
            let url=field(b["url"].s()).trim_end_matches('/');
            if !url.is_empty()&&!["http://","https://"].iter().any(|a|url.strip_prefix(a).is_some_and(|rest|rest.starts_with(|c:char|!space(c)&&c!='/'))){
                return Err(err(400,"the URL must start with http:// or https://"))
            }
            let same=p=="api"&&state.kind()=="api"&&api_target(&state.data)==if url.is_empty(){API}else{url};
            let mut key=match &b["key"]{
                J::Null=>"",
                J::Str(s) if !s.contains(['\n','\r'])&&s.chars().count()<=500=>s,
                _=>return Err(err(400,"bad key"))
            };
            if key.is_empty()&&same{key=state.data["key"].s()}
            if b["clear_key"]==J::Bool(true)||p!="api"{key=""}
            if b["model"].truth()&&(!matches!(b["model"],J::Str(_))||b["model"].s().chars().count()>200){
                return Err(err(400,"bad model name"))
            }
            let model=field(b["model"].s());
            if [field(key),state.data["key"].s(),state.env.as_str()].iter().any(|k|k.chars().count()>=8&&(url.contains(k)||model.contains(k))){
                return Err(err(400,"bad key"))
            }
            trial.data=obj!("provider"=>p,"url"=>url,"model"=>model,"key"=>field(key));
            if route=="ai-provider/save"{
                let path=self.1.as_deref().ok_or_else(||err(500,"could not write ai.json"))?;
                if !crate::preferences::outside(cfg,path)||disk::secret(path,(ascii(&trial.data,Some(0))+"\n").as_bytes()).is_err(){
                    return Err(err(500,"could not write ai.json"))
                }
                if p=="api"&&trial.env_target.is_none(){trial.env_target=Some(api_target(&trial.data).to_owned())}
                trial.saved=true;
                *state=trial;return Ok(state.public())
            }
            drop(state);
            if !same{
                trial.env.clear();
                if trial.data["key"].truth(){return Err(err(400,"save this API address before testing the key"))}
            }
            if route=="ai-provider/models"{return Ok(obj!("models"=>trial.models()?))}
            if p=="none"{return Ok(obj!("ok"=>true,"answer"=>"AI is off: nothing to test, nothing is sent anywhere."))}
            let answer=trial.complete("You answer with one short word.","Reply with OK.",None,60,None)?;
            let s=field(answer["text"].s()).chars().take(200).collect::<String>();
            Ok(obj!("ok"=>true,"answer"=>if s.is_empty(){"(empty answer)"}else{&s}))
        };
        work().map_err(|(n,e)|if n==500{(n,e)}else{(n,obj!("ok"=>false,"error"=>&e["error"]))})
    }
}
fn fenced<'a>(s:&'a str,name:&str)->&'a str{
    for (i,_) in s.match_indices("```"){
        let rest=&s[i+3..];let rest=rest.strip_prefix(name).unwrap_or(rest);
        if let Some((line,body))=rest.split_once('\n')&&line.chars().all(space)&&let Some((a,_))=body.split_once("```"){return a}
    }
    s
}
fn json_in(s:&str)->J{
    let s=fenced(field(s),"json");
    if let (Some(a),Some(b))=(s.find('{'),s.rfind('}'))&&a<b{return crate::loads(&s.as_bytes()[a..=b]).unwrap_or_default()}
    J::Null
}
impl Config{
    pub fn kind(&self)->&str{self.data["provider"].s()}
    pub fn model(&self)->&str{self.data["model"].s()}
    pub fn on(&self)->bool{self.kind()!="none"&&!self.url().is_empty()}
    fn url(&self)->&str{
        if self.data["url"].truth(){self.data["url"].s()}else{match self.kind(){"api"=>API,"local"=>LOCAL,"runner"=>&self.runner,_=>""}}
    }
    fn key(&self)->&str{
        if self.kind()!="api"{""}else if self.data["key"].truth(){self.data["key"].s()}else if self.env_target.as_deref()==Some(api_target(&self.data)){&self.env}else{""}
    }
    pub fn public(&self)->J{
        let set=self.data["key"].truth();
        obj!("provider"=>self.kind(),"url"=>&self.data["url"],"model"=>self.model(),"key_set"=>set,"key_hint"=>if set{"set"}else{""},
            "key_env"=>!self.env.is_empty(),"on"=>self.on(),"saved"=>self.saved,"defaults"=>obj!("local"=>LOCAL,"api"=>API,"runner"=>self.runner.as_str()))
    }
    fn who(&self)->&str{if self.kind()=="local"{"The local AI"}else{"The AI service"}}
    fn models(&self)->Result<Vec<String>,Response>{
        match self.kind(){
            "none"=>return Ok(vec![]),
            "runner"=>return Ok(vec!["sonnet".into(),"opus".into(),"haiku".into()]),
            _=>{}
        }
        let url=chat_url(self.url());
        let d=outbound::call(&(url.trim_end_matches("/chat/completions").to_owned()+"/models"),None,self.key(),20,self.who())?;
        let items=if matches!(d["data"],J::List(_)){&d["data"]}else{&d["models"]};
        let mut seen=std::collections::HashSet::new();
        let mut v=vec![];
        for x in items.arr(){
            if let J::Str(n)=if x["id"].truth(){&x["id"]}else{&x["name"]}&&seen.insert(n){v.push(n.clone())}
        }
        v.sort_by_cached_key(|n|fold(n));Ok(v)
    }
    pub fn complete(&self,system:&str,prompt:&str,schema:Option<&J>,timeout:u64,limit:Option<u64>)->Outcome{
        if !self.on(){return Err(err(404,"AI is off (Settings > AI)"))}
        if self.kind()=="runner"{
            let mut body=obj!("prompt"=>prompt,"model"=>if self.model().is_empty(){"sonnet"}else{self.model()},"timeout"=>timeout as i64,"system"=>system);
            if let Some(s)=schema{body.set("json_schema",s)}
            let d=outbound::call(&format!("{}/run",self.url().trim_end_matches('/')),Some(&body),"",limit.unwrap_or(timeout+15),"claude-runner")?;
            let t=d["result"].s();
            let data=if matches!(d["structured"],J::Dict(_)){d["structured"].clone()}else if schema.is_some(){json_in(t)}else{J::Null};
            return Ok(obj!("text"=>t,"json"=>data))
        }
        if self.model().is_empty(){return Err(err(400,"choose a model first (Settings > AI > Load models)"))}
        let mut sys=system.to_string();
        if let Some(s)=schema{
            sys+="\n\nAnswer with ONE JSON object matching this JSON schema, nothing else:\n";
            sys+=&ascii(s,None);
        }
        let messages=vec![obj!("role"=>"system","content"=>sys),obj!("role"=>"user","content"=>prompt)];
        let body=obj!("model"=>self.model(),"temperature"=>0.2,"stream"=>false,"messages"=>messages);
        let d=outbound::call(&chat_url(self.url()),Some(&body),self.key(),limit.unwrap_or(timeout),self.who())?;
        let Some(t)=d["choices"][0]["message"].get("content")else{return Err(err(502,&format!("{} sent an answer in an unknown format.",self.who())))};
        Ok(obj!("text"=>t.s(),"json"=>if schema.is_some(){json_in(t.s())}else{J::Null}))
    }
    pub fn diagram(&self,b:&J)->Outcome{
        let words=b["words"].s();
        if field(words).is_empty(){return Err(err(400,"describe the diagram in a few words"))}
        if words.chars().count()>4000{return Err(err(400,"at most 4000 characters"))}
        let schema=crate::loads(include_bytes!("mermaid.json")).unwrap();
        let d=self.complete(include_str!("mermaid.txt"),field(words),Some(&schema),120,Some(135))?;
        let code=match &d["json"]["mermaid"]{J::Str(t)=>t,_=>d["text"].s()};
        let code=fenced(code,"mermaid");
        if field(code).is_empty(){return Err(err(502,"The AI answered without a diagram."))}
        Ok(obj!("mermaid"=>code.trim_matches('\n').trim_end_matches(space).to_owned()+"\n"))
    }
}
