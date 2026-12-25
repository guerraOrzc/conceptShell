// PR/CI de la rama actual (⌘⇧P) con `gh`. Lo construye el paquete P2.
use crate::App;

impl App {
    pub fn pr_view(&mut self) { self.pronto("PR / CI status"); }
    pub fn pr_elegido(&mut self, _i: usize, _alt: bool) {}
}
