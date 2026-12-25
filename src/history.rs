// Historial de comandos por proyecto (⌘⇧H). Lo construye el paquete P7.
use crate::App;

impl App {
    pub fn historial_proyecto(&mut self) { self.pronto("Project history"); }
    pub fn historial_elegido(&mut self, _i: usize, _alt: bool) {}
}
