//! Generic library: windows, popups, one connection, one loop. Knows nothing about panels.
pub use wayland_client; pub use wayland_protocols::xdg::shell::client::xdg_popup::XdgPopup;
use wayland_client::{*,protocol::{*,wl_surface::WlSurface},globals::{registry_queue_init,GlobalListContents}};
use wayland_protocols::xdg::shell::client::{xdg_wm_base::{self,XdgWmBase},xdg_surface::{self,XdgSurface},xdg_toplevel::{self,XdgToplevel},xdg_popup,xdg_positioner::{self,XdgPositioner}};
use std::os::fd::AsFd;
pub enum RoleEvent{Configure(u32,u32),Closed}
/// The extension point: gives a surface a role the library does not know.
pub trait SurfaceRole{fn attach(&mut self,c:&Connection,s:&WlSurface);fn dispatch(&mut self)->Vec<RoleEvent>;fn adopt_popup(&mut self,_:&XdgPopup)->bool{false}}
enum Kind{Top(XdgSurface),Popup(XdgSurface),Custom(Box<dyn SurfaceRole>)}
struct Win{s:WlSurface,k:Kind,size:(u32,u32),color:u32,dirty:bool,open:bool,drawn:bool}
#[derive(Default)]struct St{ev:Vec<(usize,RoleEvent)>,pend:Vec<(u32,u32)>}
pub struct App{pub conn:Connection,q:EventQueue<St>,st:St,co:wl_compositor::WlCompositor,sh:wl_shm::WlShm,wm:XdgWmBase,w:Vec<Win>,pub wakeups:u32}
macro_rules! nop{($($t:ty),*)=>{$(delegate_noop!(St:ignore $t);)*}}nop!(wl_compositor::WlCompositor,wl_shm::WlShm,wl_shm_pool::WlShmPool,WlSurface,wl_buffer::WlBuffer,XdgPositioner);
impl Dispatch<wl_registry::WlRegistry,GlobalListContents> for St{fn event(_:&mut St,_:&wl_registry::WlRegistry,_:wl_registry::Event,_:&GlobalListContents,_:&Connection,_:&QueueHandle<St>){}}
impl Dispatch<XdgWmBase,()> for St{fn event(_:&mut St,b:&XdgWmBase,e:xdg_wm_base::Event,_:&(),_:&Connection,_:&QueueHandle<St>){if let xdg_wm_base::Event::Ping{serial}=e{b.pong(serial)}}}
impl Dispatch<XdgSurface,usize> for St{fn event(s:&mut St,x:&XdgSurface,e:xdg_surface::Event,i:&usize,_:&Connection,_:&QueueHandle<St>){if let xdg_surface::Event::Configure{serial}=e{x.ack_configure(serial);let p=s.pend[*i];s.ev.push((*i,RoleEvent::Configure(p.0,p.1)))}}}
impl Dispatch<XdgToplevel,usize> for St{fn event(s:&mut St,_:&XdgToplevel,e:xdg_toplevel::Event,i:&usize,_:&Connection,_:&QueueHandle<St>){match e{xdg_toplevel::Event::Configure{width,height,..}=>s.pend[*i]=(width as u32,height as u32),xdg_toplevel::Event::Close=>s.ev.push((*i,RoleEvent::Closed)),_=>{}}}}
impl Dispatch<XdgPopup,usize> for St{fn event(s:&mut St,_:&XdgPopup,e:xdg_popup::Event,i:&usize,_:&Connection,_:&QueueHandle<St>){match e{xdg_popup::Event::Configure{width,height,..}=>s.pend[*i]=(width as u32,height as u32),xdg_popup::Event::PopupDone=>s.ev.push((*i,RoleEvent::Closed)),_=>{}}}}
impl App{
 pub fn new()->App{let conn=Connection::connect_to_env().unwrap();let (g,q)=registry_queue_init::<St>(&conn).unwrap();let h=q.handle();App{co:g.bind(&h,4..=6,()).unwrap(),sh:g.bind(&h,1..=1,()).unwrap(),wm:g.bind(&h,1..=3,()).unwrap(),conn,q,st:St::default(),w:vec![],wakeups:0}}
 fn add(&mut self,size:(u32,u32),color:u32,f:impl FnOnce(&mut App,&WlSurface,usize)->Kind)->usize{let i=self.w.len();let s=self.co.create_surface(&self.q.handle(),());self.st.pend.push(size);let k=f(self,&s,i);s.commit();self.w.push(Win{s,k,size,color,dirty:false,open:true,drawn:false});i}
 pub fn window(&mut self,title:&str,size:(u32,u32),color:u32)->usize{self.add(size,color,|a,s,i|{let h=a.q.handle();let x=a.wm.get_xdg_surface(s,&h,i);let t=x.get_toplevel(&h,i);t.set_title(title.into());t.set_app_id("wui".into());Kind::Top(x)})}
 pub fn window_with_role(&mut self,mut r:Box<dyn SurfaceRole>,size:(u32,u32),color:u32)->usize{self.add(size,color,|a,s,_|{r.attach(&a.conn,s);Kind::Custom(r)})}
 pub fn popup(&mut self,parent:usize,at:(i32,i32),size:(u32,u32),color:u32)->usize{self.add(size,color,|a,s,i|{let h=a.q.handle();let x=a.wm.get_xdg_surface(s,&h,i);let p=a.wm.create_positioner(&h,());p.set_size(size.0 as i32,size.1 as i32);p.set_anchor_rect(at.0,at.1,1,1);p.set_anchor(xdg_positioner::Anchor::BottomRight);p.set_gravity(xdg_positioner::Gravity::BottomRight);
   match &mut a.w[parent].k{Kind::Top(q)|Kind::Popup(q)=>{x.get_popup(Some(q),&p,&h,i);}Kind::Custom(r)=>{let pp=x.get_popup(None,&p,&h,i);assert!(r.adopt_popup(&pp),"role has no popups");}}Kind::Popup(x)})}
 fn draw(&mut self,i:usize){let h=self.q.handle();let w=&mut self.w[i];let (a,b)=w.size;let n=(a*b*4) as usize;let fd=rustix::fs::memfd_create("b",rustix::fs::MemfdFlags::CLOEXEC).unwrap();rustix::fs::ftruncate(&fd,n as u64).unwrap();unsafe{let p=rustix::mm::mmap(std::ptr::null_mut(),n,rustix::mm::ProtFlags::READ|rustix::mm::ProtFlags::WRITE,rustix::mm::MapFlags::SHARED,&fd,0).unwrap();std::slice::from_raw_parts_mut(p as *mut u32,n/4).fill(w.color);rustix::mm::munmap(p,n).unwrap();}
  let pool=self.sh.create_pool(fd.as_fd(),n as i32,&h,());let bf=pool.create_buffer(0,a as i32,b as i32,a as i32*4,wl_shm::Format::Argb8888,&h,());w.s.attach(Some(&bf),0,0);w.s.damage_buffer(0,0,a as i32,b as i32);w.s.commit();w.dirty=false;w.drawn=true;}
 /// One blocking step for every queue on the shared connection. No timers.
 pub fn step(&mut self){loop{let mut n=self.q.dispatch_pending(&mut self.st).unwrap();for i in 0..self.w.len(){if let Kind::Custom(r)=&mut self.w[i].k{for e in r.dispatch(){n+=1;self.st.ev.push((i,e))}}}if n==0{break}}
  for (i,e) in std::mem::take(&mut self.st.ev){match e{RoleEvent::Configure(a,b)=>{let w=&mut self.w[i];if a>0{w.size.0=a}if b>0{w.size.1=b}w.dirty=true}RoleEvent::Closed=>self.w[i].open=false}}
  for i in 0..self.w.len(){if self.w[i].dirty&&self.w[i].open{self.draw(i)}}
  self.conn.flush().unwrap();if let Some(g)=self.conn.prepare_read(){let fd=self.conn.as_fd();rustix::event::poll(&mut [rustix::event::PollFd::new(&fd,rustix::event::PollFlags::IN)],None).unwrap();self.wakeups+=1;let _=g.read();}}
 pub fn ready(&self,i:usize)->bool{self.w[i].open&&self.w[i].drawn}
}
