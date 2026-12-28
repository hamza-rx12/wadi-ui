// One text change through shaping, layout, recording and rasterising: everything, or only what changed.
use std::time::Instant;use vello_cpu::{*,kurbo::{Rect,RoundedRect,Shape},color::AlphaColor};use taffy::prelude::*;
struct Tx{f:parley::FontContext,l:parley::LayoutContext<[u8;4]>}type L=parley::Layout<[u8;4]>;
impl Tx{fn shape(&mut self,s:&str)->L{let mut b=self.l.ranged_builder(&mut self.f,s,1.6,true);b.push_default(parley::StyleProperty::FontSize(14.));let mut t=b.build(s);t.break_all_lines(None);t}}
struct El{l:L,r:Rect,pill:bool}
fn draw(c:&mut RenderContext,res:&mut Resources,e:&El,ox:f64,oy:f64){if e.pill{c.set_paint(AlphaColor::from_rgba8(60,62,78,255));let r=Rect::new(e.r.x0-ox,e.r.y0-oy,e.r.x1-ox,e.r.y1-oy);c.fill_path(&RoundedRect::from_rect(r,8.).to_path(0.1));}c.set_paint(AlphaColor::from_rgba8(240,240,244,255));for l in e.l.lines(){for i in l.items(){if let parley::PositionedLayoutItem::GlyphRun(g)=i{let run=g.run();let (x,y)=((e.r.x0-ox) as f32+8.,(e.r.y0-oy) as f32+6.);let _=c.glyph_run(res,run.font()).font_size(run.font_size()).fill_glyphs(g.positioned_glyphs().map(move|q|Glyph{id:q.id,x:q.x+x,y:q.y+y}));}}}}
fn med(mut v:Vec<f64>)->f64{v.sort_by(f64::total_cmp);v[v.len()/2]}
fn main(){let mut tx=Tx{f:parley::FontContext::new(),l:parley::LayoutContext::new()};let mut s=RenderSettings::default();s.num_threads=0;
 for (name,w,h,cols,rows) in [("bar 2880x51, 12 items",2880usize,51usize,12usize,1usize),("window 1440x900, 25 rows",1440,900,3,25),("window 2880x1800, 50 rows",2880,1800,4,50)]{
  let mut buf=vec![0u8;w*h*4];let n=cols*rows;let mut tr:TaffyTree<()>=TaffyTree::new();let mut els=vec![];let mut leaves=vec![];
  for i in 0..n{let l=tx.shape(&format!("Item {i} 10:41:{:02}",i%60));let leaf=tr.new_leaf(Style{size:taffy::Size{width:length(l.width()+16.),height:length(35.0f32)},..Default::default()}).unwrap();leaves.push(leaf);els.push(El{l,r:Rect::ZERO,pill:i%3==0});}
  let rs:Vec<_>=leaves.chunks(cols).map(|c|tr.new_with_children(Style{justify_content:JustifyContent::SPACE_BETWEEN,size:taffy::Size{width:percent(1.0f32),height:auto()},..Default::default()},c).unwrap()).collect();let root=tr.new_with_children(Style{flex_direction:FlexDirection::Column,size:taffy::Size{width:length(w as f32),height:length(h as f32)},..Default::default()},&rs).unwrap();
  let place=|tr:&TaffyTree<()>,els:&mut [El]|{for (ri,r) in rs.iter().enumerate(){let y=tr.layout(*r).unwrap().location.y;for c in 0..cols{let q=ri*cols+c;let a=tr.layout(leaves[q]).unwrap();let (x,y)=(a.location.x as f64,(a.location.y+y) as f64);els[q].r=Rect::new(x,y,x+a.size.width as f64,y+a.size.height as f64);}}};
  tr.compute_layout(root,taffy::Size::MAX_CONTENT).unwrap();place(&tr,&mut els);
  let mut res=Resources::new();let mut full=RenderContext::new_with(w as u16,h as u16,s);
  full.set_paint(AlphaColor::from_rgba8(28,29,36,255));full.fill_rect(&Rect::new(0.,0.,w as f64,h as f64));for e in &els{draw(&mut full,&mut res,e,0.,0.)}full.flush();let mut pb=buf.clone();full.render(PixmapMut::new(w as u16,h as u16,&mut pb).unwrap(),&mut res);let mut moved=0;
  let (mut a,mut b,mut c,mut d)=(vec![],vec![],vec![],vec![]);let k=n/2;
  for f in 0..120{let t=Instant::now();let l=tx.shape(&format!("Item {k} 10:42:{:02}",f%60));a.push(t.elapsed().as_secs_f64()*1e6);
   let t=Instant::now();let mut st=tr.style(leaves[k]).unwrap().clone();st.size.width=length(l.width()+16.);tr.set_style(leaves[k],st).unwrap();tr.compute_layout(root,taffy::Size::MAX_CONTENT).unwrap();let old:Vec<Rect>=els.iter().map(|e|e.r).collect();place(&tr,&mut els);b.push(t.elapsed().as_secs_f64()*1e6);els[k].l=l;
   let t=Instant::now();full.reset();full.set_paint(AlphaColor::from_rgba8(28,29,36,255));full.fill_rect(&Rect::new(0.,0.,w as f64,h as f64));for e in &els{draw(&mut full,&mut res,e,0.,0.)}full.flush();full.render(PixmapMut::new(w as u16,h as u16,&mut buf).unwrap(),&mut res);c.push(t.elapsed().as_secs_f64()*1e6);
   // only the damaged rectangle, drawn in place into the big buffer
   let t=Instant::now();let mut q=old[k].union(els[k].r);let mut m=0;for (o,e) in old.iter().zip(&els){if *o!=e.r{q=q.union(*o).union(e.r);m+=1}}moved=moved.max(m);let q=q.expand();let q=Rect::new(q.x0.max(0.),q.y0.max(0.),q.x1.min(w as f64),q.y1.min(h as f64));let mut p=RenderContext::new_with(q.width() as u16,q.height() as u16,s);p.set_paint(AlphaColor::from_rgba8(28,29,36,255));p.fill_rect(&Rect::new(0.,0.,q.width(),q.height()));for e in &els{if e.r.overlaps(q){draw(&mut p,&mut res,e,q.x0,q.y0)}}p.flush();
   let mut rs=RasterizerSettings::default();rs.target_init=TargetInit::SrcOver;rs.offset=(q.x0 as i32,q.y0 as i32);p.render_with(PixmapMut::new(w as u16,h as u16,&mut pb).unwrap(),&mut res,rs);d.push(t.elapsed().as_secs_f64()*1e6);
}
  // partial must equal full
  let bad=pb.iter().zip(&buf).filter(|(a,b)|a.abs_diff(**b)>1).count();
  println!("{name:<27} shape {:5.1}  layout {:6.1}  draw all {:8.1}  draw damage {:6.1} us | elements moved {moved}, bytes that differ from a full redraw: {bad}",med(a),med(b),med(c),med(d));}
}
