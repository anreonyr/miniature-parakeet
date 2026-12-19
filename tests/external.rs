//! Independent consumer crate, with no native graphics dependency.
use gpu::{backend::*, *};
use std::rc::Rc;

#[derive(Clone)]
struct Driver;
struct Storage(u64);
struct Program;
struct Finished;

impl Fence for Finished {
    fn poll(&self) -> Result<bool, BackendError> {
        Ok(true)
    }

    fn wait(&self) -> Result<(), BackendError> {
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

    fn buffer(&self, d: BufferDesc) -> Result<Storage, BackendError> {
        Ok(Storage(d.size))
    }

    fn texture(&self, _: TextureDesc) -> Result<(), BackendError> {
        Ok(())
    }

    fn shader(&self, _: &str) -> Result<(), BackendError> {
        Ok(())
    }

    fn pipeline(&self, _: &PipelineDesc<Self>) -> Result<Program, BackendError> {
        Ok(Program)
    }

    fn sampler(&self) -> Result<(), BackendError> {
        Ok(())
    }

    fn bindings(&self, _: &Pipeline<Self>, _: &[Binding<Self>]) -> Result<(), BackendError> {
        Ok(())
    }

    fn encode(&self, ops: &[Op<Self>]) -> Result<usize, BackendError> {
        match ops {
            [Op::Write(buffer, 0, data)] if data.len() as u64 == buffer.native(self).0 => {
                Ok(data.len())
            }
            _ => Err(BackendError::new("unsupported")),
        }
    }

    fn submit(&self, n: usize, dependencies: &[Dependency]) -> Result<Rc<dyn Fence>, BackendError> {
        assert_eq!(n, 16);
        assert_eq!(dependencies[0].from, Access::Empty);
        assert_eq!(dependencies[0].to, Access::Written);
        Ok(Rc::new(Finished))
    }

    fn read(&self, _: &Texture<Self>, _: Dependency) -> Result<Vec<u8>, BackendError> {
        Err(BackendError::new("unsupported"))
    }
}

#[test]
fn external_backend() -> Result<(), Box<dyn std::error::Error>> {
    let (d, mut q) = Device::pair(Rc::new(Driver));
    let b = d.create_buffer(BufferDesc {
        size: 16,
        usage: BufferUsage::Uniform,
    })?;
    q.write_buffer(&b, 0, &[1; 16])?.wait()?;
    assert_eq!(q.pending(), 0);
    Ok(())
}
