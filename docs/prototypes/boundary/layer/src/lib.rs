//! Panels, as an outside crate: its own event queue on the library's connection.
use wui::{*,wayland_client::{*,protocol::{wl_surface::WlSurface,wl_registry},globals::{registry_queue_init,GlobalListContents}}};use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1::*,zwlr_layer_surface_v1::{self,*}};
#[derive(Default)]struct St(Vec<RoleEvent>);delegate_noop!(St:ignore ZwlrLayerShellV1);
impl Dispatch<wl_registry::WlRegistry,GlobalListContents> for St{fn event(_:&mut St,_:&wl_registry::WlRegistry,_:wl_registry::Event,_:&GlobalListContents,_:&Connection,_:&QueueHandle<St>){}}
impl Dispatch<ZwlrLayerSurfaceV1,()> for St{fn event(s:&mut St,l:&ZwlrLayerSurfaceV1,e:zwlr_layer_surface_v1::Event,_:&(),_:&Connection,_:&QueueHandle<St>){match e{zwlr_layer_surface_v1::Event::Configure{serial,width,height}=>{l.ack_configure(serial);s.0.push(RoleEvent::Configure(width,height))}zwlr_layer_surface_v1::Event::Closed=>s.0.push(RoleEvent::Closed),_=>{}}}}
pub struct Panel{pub height:u32,q:Option<(EventQueue<St>,ZwlrLayerSurfaceV1)>,st:St}
impl Panel{pub fn top(height:u32)->Panel{Panel{height,q:None,st:St::default()}}}
impl SurfaceRole for Panel{
 fn attach(&mut self,c:&Connection,s:&WlSurface){let (g,q)=registry_queue_init::<St>(c).unwrap();let sh:ZwlrLayerShellV1=g.bind(&q.handle(),1..=4,()).unwrap();let l=sh.get_layer_surface(s,None,Layer::Top,"panel".into(),&q.handle(),());l.set_size(0,self.height);l.set_anchor(Anchor::Top|Anchor::Left|Anchor::Right);l.set_exclusive_zone(self.height as i32);self.q=Some((q,l));}
 fn dispatch(&mut self)->Vec<RoleEvent>{self.q.as_mut().unwrap().0.dispatch_pending(&mut self.st).unwrap();std::mem::take(&mut self.st.0)}
 fn adopt_popup(&mut self,p:&XdgPopup)->bool{self.q.as_ref().unwrap().1.get_popup(p);true}
}
