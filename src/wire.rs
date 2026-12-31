// TCP admission and total request deadlines, adapted from keyboard-server.
use super::*;
use std::{
    cell::Cell, io::BufReader, net::{Shutdown, TcpListener, TcpStream},
    sync::{atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

pub const SLOTS: usize = 96;

thread_local! {
    static PEER:std::cell::RefCell<Option<TcpStream>>=const{std::cell::RefCell::new(None)};
}

pub fn peer_copy()->Option<TcpStream>{
    PEER.with_borrow(|p|p.as_ref().and_then(|s|s.try_clone().ok()))
}
pub fn set_peer(peer:Option<TcpStream>){PEER.replace(peer);}
pub fn reply_timeout(){
    PEER.with_borrow(|peer|{
        if let Some(socket)=peer {let _=socket.set_write_timeout(Some(Duration::from_secs(2)));}
    });
}
pub fn disconnected()->bool {
    if crate::shutdown::stopping(){return true}
    PEER.with_borrow(|peer|{
        let Some(socket)=peer else {return false};
        if socket.set_nonblocking(true).is_err(){return false}
        let result=socket.peek(&mut [0]);
        let _=socket.set_nonblocking(false);
        match result {
            // A FIN counts as gone. Browsers and Caddy close this way, none half-closes
            // and waits, and an abandoned question or rendering must not run on.
            Ok(n)=>n==0,
            Err(e)=>!matches!(e.kind(),io::ErrorKind::WouldBlock|io::ErrorKind::Interrupted),
        }
    })
}
pub struct Clock {
    end: Cell<Instant>,
    head: Cell<bool>,
    last: Cell<Instant>,
}

impl Clock {
    pub fn new() -> Self {
        Self { end: Cell::new(Instant::now()), head: Cell::new(true),last:Cell::new(Instant::now()) }
    }

    pub fn begin(&self, body: Option<usize>) {
        self.head.set(body.is_none());
        self.progress();
        let seconds = 10 + (body.unwrap_or(0) >> 16) as u64;
        self.end.set(Instant::now() + Duration::from_secs(seconds));
    }

    fn surrender(&self, waiting: &AtomicBool) -> bool {
        self.head.get() && waiting.swap(false, Ordering::Relaxed)
    }

    pub fn progress(&self) { self.last.set(Instant::now()) }
    fn deadline(&self)->Instant {
        if self.head.get() {self.end.get()}
        else {self.end.get().min(self.last.get()+Duration::from_secs(5))}
    }
    pub fn expired(&self) -> bool { Instant::now() >= self.deadline() }
}

struct Wire<'a> {
    socket: &'a TcpStream,
    clock: &'a Clock,
    waiting: &'a AtomicBool,
}

impl Read for Wire<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let head = self.clock.head.get();
        loop {
            // Only an incomplete head (including idle keep-alive) yields.
            if self.clock.surrender(self.waiting) {
                self.socket.shutdown(Shutdown::Both)?;
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            let left =
                self.clock.deadline().saturating_duration_since(Instant::now());
            if left.is_zero() { return Err(io::ErrorKind::TimedOut.into()) }
            let timeout =
                if head {
                    left.min(Duration::from_millis(100))
                } else { left };
            self.socket.set_read_timeout(Some(timeout))?;
            match self.socket.read(buf) {
                Err(e) if
                    matches!(e.kind(), io::ErrorKind::WouldBlock |
                        io::ErrorKind::TimedOut) => continue,
                result => return result,
            }
        }
    }
}

struct Slot(mpsc::SyncSender<()>);
impl Drop for Slot {
    fn drop(&mut self) { let _ = self.0.send(()); }
}

pub fn drain(socket: &TcpStream, remaining: usize) -> io::Result<()> {
    socket.shutdown(Shutdown::Write)?;
    let mut socket = socket;
    discard(remaining, Instant::now() + Duration::from_secs(2),
        |buf, left|
            { socket.set_read_timeout(Some(left))?; socket.read(buf) })
}

fn discard(remaining: usize, end: Instant,
    mut read: impl FnMut(&mut [u8], Duration) -> io::Result<usize>)
    -> io::Result<()> {
    let mut buf = [0; 16384];
    let mut left = remaining.min(2 << 20);
    while left > 0 {
        let time = end.saturating_duration_since(Instant::now());
        if time.is_zero() { break }
        let n = left.min(buf.len());
        let used = read(&mut buf[..n], time)?;
        if used == 0 { break }
        left -= used;
    }
    Ok(())
}

#[test]
fn only_one_head_yields_and_never_a_body() {
    let clock = Clock::new();
    let waiting = AtomicBool::new(true);
    clock.begin(Some(131072));
    assert!(!clock.surrender(&waiting));
    clock.begin(None);
    assert!(clock.surrender(&waiting));
    assert!(!clock.surrender(&waiting));
}

#[test]
fn discard_is_bounded_by_time_and_bytes() {
    let mut total = 0;
    discard(3 << 20, Instant::now() + Duration::from_secs(2),
            |buf, left|
                {
                    assert!(left <= Duration::from_secs(2));
                    total += buf.len();
                    Ok(buf.len())
                }).unwrap();
    assert_eq!(total, 2 << 20);
    discard(1, Instant::now(), |_, _| panic!("read past deadline")).unwrap();
}

impl Default for Clock {
    fn default() -> Self { Self::new() }
}
// Transient accept failures include per-process and system FD pressure.
// Sleep before retrying so the listener cannot spin while workers drain.
pub fn accepting<T>(mut accept:impl FnMut()->io::Result<T>)->io::Result<T> {
    loop {
        match accept() {
            Ok(item)=>return Ok(item),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}
pub fn serve(listener: TcpListener, app: Arc<http::App>) -> io::Result<()> {
    let pressure = Arc::new(AtomicBool::new(false));
    let (send, recv) = mpsc::sync_channel(SLOTS);
    for _ in 0..SLOTS { send.send(()).unwrap() }
    loop {
        let (socket,_)=accepting(||listener.accept())?;
        if recv.try_recv().is_err() {
            pressure.store(true, Ordering::Relaxed);
            recv.recv().unwrap();
            pressure.store(false, Ordering::Relaxed)
        }
        let slot = Slot(send.clone());
        let app = app.clone();
        let waiting = pressure.clone();
        let _ =
            std::thread::Builder::new().stack_size(4 <<
                        20).spawn(move || -> io::Result<()>
                    {
                        let _slot = slot;
                        socket.set_nodelay(true)?;
                        PEER.replace(socket.try_clone().ok());
                        socket.set_write_timeout(Some(Duration::from_secs(10)))?;
                        socket2::SockRef::from(&socket).set_send_buffer_size(65536)?;
                        let clock = Clock::new();
                        let input =
                            BufReader::new(Wire {
                                    socket: &socket,
                                    clock: &clock,
                                    waiting: &waiting,
                                });
                        let remaining = http::serve(&app, input, &socket, &clock)?;
                        if remaining > 0 { drain(&socket, remaining)? }
                        Ok(())
                    });
    }
}
