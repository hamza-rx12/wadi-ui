fn main(){let mut a=wui::App::new();let w=a.window("Notes",(900,600),0xff2d6a4f);while !a.ready(w){a.step()}a.popup(w,(60,60),(300,200),0xffffd166);loop{a.step()}}
