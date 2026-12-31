//! Safe Linux SIGTERM handling. Coreutils blocks TERM before any worker threads
//! are created. A pending TERM is visible through procfs even without a handler.
use std::{env,fs,io,os::unix::process::CommandExt,process::Command,thread,time::{Instant,Duration},
    sync::atomic::{AtomicBool,AtomicUsize,Ordering::SeqCst}};
static STOP:AtomicBool=AtomicBool::new(false);
static ACTIVE:AtomicUsize=AtomicUsize::new(0);
pub struct Work;
impl Drop for Work{fn drop(&mut self){ACTIVE.fetch_sub(1,SeqCst);}}
pub fn stopping()->bool{STOP.load(SeqCst)}
pub fn begin()->Option<Work>{
    ACTIVE.fetch_add(1,SeqCst);
    let w=Work;
    if stopping(){None}else{Some(w)}
}
fn term(status:&str,field:&str)->bool{
    status.lines().find_map(|s|s.strip_prefix(field)).and_then(|s|u64::from_str_radix(s.trim(),16).ok())
        .is_some_and(|mask|mask&(1<<14)!=0)
}
pub fn watch()->io::Result<()>{
    if !term(&fs::read_to_string("/proc/self/status")?,"SigBlk:"){
        if env::var_os("LECTARIA_TERM_BLOCKED").is_some(){return Err(io::Error::other("could not block SIGTERM"))}
        return Err(Command::new("/usr/bin/env").arg("--block-signal=TERM")
            .arg(env::current_exe()?).args(env::args_os().skip(1)).env("LECTARIA_TERM_BLOCKED","1").exec())
    }
    thread::Builder::new().name("shutdown".into()).spawn(||{
        loop{
            thread::sleep(Duration::from_millis(200));
            if fs::read_to_string("/proc/self/status").is_ok_and(|s|term(&s,"ShdPnd:")||term(&s,"SigPnd:")){break}
        }
        STOP.store(true,SeqCst);
        let start=Instant::now();
        while ACTIVE.load(SeqCst)>0&&start.elapsed()<Duration::from_secs(4){
            thread::sleep(Duration::from_millis(10))
        }
        std::process::exit(0)
    })?;
    Ok(())
}
