// The same retained tree of labels, updated through four programming models.
use std::{alloc::*,cell::{Cell,RefCell},rc::Rc,sync::atomic::{AtomicUsize,Ordering::Relaxed},time::Instant,hint::black_box};
struct A;static LIVE:AtomicUsize=AtomicUsize::new(0);static NUM:AtomicUsize=AtomicUsize::new(0);
unsafe impl GlobalAlloc for A{unsafe fn alloc(&self,l:Layout)->*mut u8{LIVE.fetch_add(l.size(),Relaxed);NUM.fetch_add(1,Relaxed);unsafe{System.alloc(l)}}unsafe fn dealloc(&self,p:*mut u8,l:Layout){LIVE.fetch_sub(l.size(),Relaxed);unsafe{System.dealloc(p,l)}}}
#[global_allocator]static G:A=A;
#[derive(Clone)]struct Node{text:String,color:u32,dirty:bool}
struct Tree{n:Vec<Node>,dirty:Vec<usize>}type T=Rc<RefCell<Tree>>;
impl Tree{fn text(&mut self,i:usize,s:&str){let n=&mut self.n[i];if n.text!=s{n.text.clear();n.text.push_str(s);if !n.dirty{n.dirty=true;self.dirty.push(i)}}}fn color(&mut self,i:usize,c:u32){let n=&mut self.n[i];if n.color!=c{n.color=c;if !n.dirty{n.dirty=true;self.dirty.push(i)}}}fn take(&mut self)->usize{let k=self.dirty.len();for i in self.dirty.drain(..){self.n[i].dirty=false}k}}
fn tree(n:usize)->T{Rc::new(RefCell::new(Tree{n:(0..n).map(|i|Node{text:format!("item {i} value 0"),color:0,dirty:false}).collect(),dirty:Vec::with_capacity(n)}))}
// --- minimal own signals
#[derive(Default)]struct Rt{subs:Vec<Vec<u32>>,fx:Vec<Option<Rc<dyn Fn()>>>,q:Vec<u32>,cur:Option<u32>}
thread_local!{static RT:RefCell<Rt>=RefCell::default();static DEPTH:Cell<u32>=const{Cell::new(0)}}
struct Sig<V>{id:u32,v:Rc<RefCell<V>>}impl<V> Clone for Sig<V>{fn clone(&self)->Self{Sig{id:self.id,v:self.v.clone()}}}
impl<V:Clone+PartialEq> Sig<V>{fn new(v:V)->Self{RT.with_borrow_mut(|r|{r.subs.push(vec![]);Sig{id:r.subs.len()as u32-1,v:Rc::new(RefCell::new(v))}})}
 fn get(&self)->V{RT.with_borrow_mut(|r|if let Some(c)=r.cur{let s=&mut r.subs[self.id as usize];if !s.contains(&c){s.push(c)}});self.v.borrow().clone()}
 fn set(&self,v:V){if *self.v.borrow()==v{return}*self.v.borrow_mut()=v;RT.with_borrow_mut(|r|{let s=std::mem::take(&mut r.subs[self.id as usize]);for e in &s{if !r.q.contains(e)||s.len()>64{r.q.push(*e)}}});if DEPTH.get()==0{flush()}}}
fn run(e:u32){let f=RT.with_borrow_mut(|r|{r.cur=Some(e);r.fx[e as usize].clone()});if let Some(f)=f{f()}RT.with_borrow_mut(|r|r.cur=None)}
fn flush(){loop{let q=RT.with_borrow_mut(|r|std::mem::take(&mut r.q));if q.is_empty(){break}for e in q{run(e)}}}
fn effect(f:impl Fn()+'static){let e=RT.with_borrow_mut(|r|{r.fx.push(Some(Rc::new(f)));r.fx.len()as u32-1});run(e)}
fn batch(f:impl FnOnce()){DEPTH.set(DEPTH.get()+1);f();DEPTH.set(DEPTH.get()-1);if DEPTH.get()==0{flush()}}
fn bench(name:&str,n:usize,k:usize,mut f:impl FnMut(u32)->usize){let it=(200_000/(n.max(k*20))).max(60);for r in 0..20{f(r+1);}let a=NUM.load(Relaxed);let mut v:Vec<f64>=Vec::with_capacity(it);let a0=NUM.load(Relaxed)-a;let _=a0;let a=NUM.load(Relaxed);for r in 0..it{let t=Instant::now();let d=f(r as u32+100);v.push(t.elapsed().as_nanos()as f64/1e3);assert_eq!(d,k,"{name}");}let al=(NUM.load(Relaxed)-a)as f64/it as f64;v.sort_by(f64::total_cmp);println!("{n:5} labels, {k:3} changed | {name:<34} {:9.2} us  {al:8.0} allocations",v[it/2]);}
fn main(){for (n,k) in [(100,1),(100,10),(2000,1),(2000,200)]{
 let step=n/k;
 {let t=tree(n);bench("direct handles",n,k,|r|{let mut t=t.borrow_mut();for j in 0..k{t.text(j*step,&format!("item {j} value {r}"))}t.take()});}
 {let t=tree(n);let m=LIVE.load(Relaxed);let s:Vec<Sig<u32>>=(0..n).map(|_|Sig::new(0)).collect();for (i,s) in s.iter().cloned().enumerate(){let t=t.clone();effect(move||{let v=s.get();t.borrow_mut().text(i,&format!("item {} value {v}",i/step))})}if k==1{println!("{n:5} labels: own signals add {} bytes per binding",(LIVE.load(Relaxed)-m)/n)}t.borrow_mut().take();bench("own signals, one per label",n,k,|r|{batch(||for j in 0..k{s[j*step].set(r)});t.borrow_mut().take()});RT.with_borrow_mut(|r|*r=Rt::default());}
 {use floem_reactive::*;let t=tree(n);let m=LIVE.load(Relaxed);let s:Vec<_>=(0..n).map(|_|create_rw_signal(0u32)).collect();for (i,s) in s.iter().copied().enumerate(){let t=t.clone();create_effect(move|_|{let v=s.get();t.borrow_mut().text(i,&format!("item {} value {v}",i/step))})}if k==1{println!("{n:5} labels: floem_reactive adds {} bytes per binding",(LIVE.load(Relaxed)-m)/n)}t.borrow_mut().take();bench("floem_reactive, one per label",n,k,|r|{floem_reactive::batch(||for j in 0..k{s[j*step].set(r)});t.borrow_mut().take()});}
 let view=|st:&[u32],o:usize|->Vec<(String,u32)>{st.iter().enumerate().map(|(i,v)|(format!("item {} value {v}",(o+i)/step),0)).collect()};
 {let t=tree(n);let mut st=vec![0u32;n];let mut old=view(&st,0);bench("rebuild whole view, diff",n,k,|r|{for j in 0..k{st[j*step]=r}let new=view(&st,0);let mut t=t.borrow_mut();for (i,(a,b)) in old.iter().zip(&new).enumerate(){if a!=b{t.text(i,&b.0);t.color(i,b.1)}}old=black_box(new);t.take()});}
 {let t=tree(n);let mut st=vec![0u32;n];let g=20;let mut old:Vec<_>=st.chunks(g).enumerate().map(|(c,s)|(s.to_vec(),view(s,c*g))).collect();bench("rebuild changed component (20)",n,k,|r|{for j in 0..k{st[j*step]=r}let mut t=t.borrow_mut();for (c,s) in st.chunks(g).enumerate(){if old[c].0!=s{let new=view(s,c*g);for (i,(a,b)) in old[c].1.iter().zip(&new).enumerate(){if a!=b{t.text(c*g+i,&b.0)}}old[c]=(s.to_vec(),new)}}t.take()});}
 // Lua: the whole description rebuilt, or one bound function per label
 {let l=mlua::Lua::new();l.load(format!("st={{}} for i=1,{n} do st[i]=0 end function view() local t={{}} for i=1,#st do t[i]={{type='label',color=0,text='item '..((i-1)//{step})..' value '..st[i]}} end return t end function bound(i) return 'item '..((i-1)//{step})..' value '..st[i] end")).exec().unwrap();
  let st:mlua::Table=l.globals().get("st").unwrap();let vf:mlua::Function=l.globals().get("view").unwrap();let bf:mlua::Function=l.globals().get("bound").unwrap();
  let t=tree(n);bench("Lua: rebuild whole view, compare",n,k,|r|{for j in 0..k{st.raw_set(j*step+1,r).unwrap()}let v:mlua::Table=vf.call(()).unwrap();let mut t=t.borrow_mut();for (i,e) in v.sequence_values::<mlua::Table>().enumerate(){let e=e.unwrap();let s:mlua::LuaString=e.raw_get("text").unwrap();t.text(i,&s.to_str().unwrap());t.color(i,e.raw_get("color").unwrap())}t.take()});
  let t=tree(n);bench("Lua: one bound function per label",n,k,|r|{let mut t=t.borrow_mut();for j in 0..k{st.raw_set(j*step+1,r).unwrap();let s:mlua::LuaString=bf.call(j*step+1).unwrap();t.text(j*step,&s.to_str().unwrap())}t.take()});}
 println!();}}
