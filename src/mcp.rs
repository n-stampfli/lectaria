//! One JSON-RPC envelope per line, stdout reserved for replies.
use crate::{ai,J,http::App,text::space};
use std::io::{self,BufRead,Read,Write};
const LIMIT:u64=12<<20;
fn failure(id:&J,code:i64,msg:&str)->J{
    obj!("jsonrpc"=>"2.0","id"=>id,"error"=>obj!("code"=>code,"message"=>msg))
}
pub fn name(j:Option<&J>)->String{
    match j{
        None=>String::new(),Some(J::Null)=>"None".into(),Some(J::Bool(true))=>"True".into(),Some(J::Bool(false))=>"False".into(),
        Some(J::Str(s))=>s.clone(),Some(d)=>crate::json::encode(d,false,None,false)
    }
}
fn handle(app:&App,msg:&J,client:&mut String)->J{
    let id=&msg["id"];
    if msg["jsonrpc"].s()!="2.0"||!matches!(msg["method"],J::Str(_)){
        return failure(id,-32600,"invalid request")
    }
    if msg.get("id").is_none(){return J::Null}
    let p=&msg["params"];
    if p.truth()&&!matches!(p,J::Dict(_)){return failure(id,-32602,"params must be an object")}
    let result=match msg["method"].s(){
        "ping"=>obj!(),
        "tools/list"=>obj!("tools"=>ai::tools(app)),
        "initialize"=>{
            let s=p["clientInfo"]["name"].s().trim_matches(space);
            if !s.is_empty(){*client=format!("mcp:{}",s.chars().take(60).collect::<String>())}
            let version=match p["protocolVersion"].s(){v@("2025-03-26"|"2024-11-05")=>v,_=>"2025-06-18"};
            let mut instructions=include_str!("instructions.txt").to_owned();
            if !app.cfg["writable"].yes(){instructions+=" This server is read-only (NOTES_APP_WRITE is not 1)."}
            obj!("protocolVersion"=>version,"capabilities"=>obj!("tools"=>obj!("listChanged"=>false)),
                 "serverInfo"=>obj!("name"=>"notes-app","version"=>"0.1.0"),"instructions"=>instructions)
        }
        "tools/call"=>{
            let tool=p["name"].s();
            if !ai::known(tool){return failure(id,-32602,&format!("unknown tool: {}",name(Some(&p["name"]))))}
            let Some(_active)=crate::shutdown::begin()else{return failure(id,-32603,"shutting down")};
            app.refresh_settings();
            let (d,is_error)=match ai::call(app,tool,&p["arguments"],client){
                Ok(d)=>(d,false),Err((_,e))=>(e,true)
            };
            let text=crate::json::encode(&d,false,None,false);
            obj!("content"=>vec![obj!("type"=>"text","text"=>text)],"isError"=>is_error)
        }
        method=>return failure(id,-32601,&format!("method not found: {method}"))
    };
    obj!("jsonrpc"=>"2.0","id"=>id,"result"=>result)
}
pub fn serve(app:&App)->io::Result<()>{
    eprintln!("notes-app mcp: {} on stdio",if app.cfg["writable"].yes(){"EDITABLE"}else{"read-only"});
    let mut client=String::from("mcp");
    let mut input=io::stdin().lock();let mut out=io::stdout().lock();
    let mut bytes=vec![];
    loop{
        bytes.clear();
        if input.by_ref().take(LIMIT+1).read_until(b'\n',&mut bytes)?==0{break}
        if bytes.len() as u64>LIMIT&&bytes.last()!=Some(&b'\n'){input.skip_until(b'\n')?;}
        if bytes.len() as u64<=LIMIT&&bytes.iter().all(u8::is_ascii_whitespace){continue}
        let msg=if bytes.len() as u64>LIMIT{None}else{crate::loads(&bytes).ok()};
        let mut emit=|item:&J|->io::Result<()>{
            if !item.null(){write!(out,"{}",crate::json::encode(item,false,None,false))?}
            Ok(())
        };
        match msg{
            None=>emit(&failure(&J::Null,-32700,"parse error"))?,
            Some(J::List(items))=>{
                let mut any=false;
                for m in items{
                    let r=handle(app,&m,&mut client);
                    if !r.null(){
                        write!(out,"{}",if any{", "}else{"["})?;
                        any=true;
                        write!(out,"{}",crate::json::encode(&r,false,None,false))?;
                    }
                }
                if !any{continue}out.write_all(b"]")?;
            }
            Some(m)=>{
                let r=handle(app,&m,&mut client);if r.null(){continue}emit(&r)?
            }
        }
        out.write_all(b"\n")?;out.flush()?
    }
    Ok(())
}
