//! Independent consumer crate, with no native graphics dependency.
use gpu::{backend::*, *};
use std::rc::Rc;
#[derive(Clone)]
struct Driver;
struct Storage(u64);
struct Program;
struct Finished;
impl Fence for Finished {
    fn poll(&self) -> Result<bool> {
        Ok(true)
    }
    fn wait(&self) -> Result<()> {
        Ok(())
    }
    fn retire(&self, _: Retained) {}
}
impl Backend for Driver {
    type Buffer = Storage;
    type Texture = ();
    type Commands = usize;
    type Target = ();
    type Shader = ();
    type Pipeline = Program;
    type Bindings = ();
    type Sampler = ();
    fn buffer(&self, d: BufferDesc) -> Result<Storage> {
        Ok(Storage(d.size))
    }
    fn texture(&self, _: TextureDesc) -> Result<()> {
        Ok(())
    }
    fn shader(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn pipeline(&self, _: &PipelineDesc<Self>) -> Result<Program> {
        Ok(Program)
    }
    fn sampler(&self) -> Result<()> {
        Ok(())
    }
    fn bindings(&self, _: &Pipeline<Self>, _: &[Binding<Self>]) -> Result<()> {
        Ok(())
    }
    fn encode(&self, ops: &[Op<Self>]) -> Result<usize> {
        match ops {
            [Op::Write(buffer, 0, data)] if data.len() as u64 == buffer.native(self).0 => {
                Ok(data.len())
            }
            _ => Err(Error::Invalid("unsupported")),
        }
    }
    fn submit(&self, n: usize, plan: &[Dependency]) -> Result<Rc<dyn Fence>> {
        assert_eq!(n, 16);
        assert_eq!(plan[0].from, Access::Undefined);
        assert_eq!(plan[0].to, Access::TransferWrite);
        Ok(Rc::new(Finished))
    }
    fn read(&self, _: &Texture<Self>, _: Dependency) -> Result<Vec<u8>> {
        Err(Error::Invalid("unsupported"))
    }
}
#[test]
fn external_backend() -> Result<()> {
    let (d, mut q) = Device::pair(Rc::new(Driver));
    let b = d.create_buffer(BufferDesc {
        size: 16,
        usage: Usage::Uniform,
    })?;
    q.write_buffer(&b, 0, &[1; 16])?.wait()?;
    assert_eq!(q.pending(), 0);
    Ok(())
}
