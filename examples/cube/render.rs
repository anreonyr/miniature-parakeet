//! Frame scheduling is application policy. Each slot tracks only its own uses.
use super::*;

impl<B: Backend> Cube<B> {
    fn prepare_next_slot(&mut self, queue: &mut Queue<B>, elapsed: f32) -> AppResult<usize> {
        let index = self.next_slot;
        let slot = &mut self.slots[index];
        slot.last.wait()?;
        let mvp = self.projection
            * Mat4::from_rotation_x(-0.42)
            * Mat4::from_rotation_y(elapsed * 0.85 + 0.55);
        let cols = mvp.to_cols_array();
        let write = queue.write_buffer(&slot.uniform, 0, bytemuck::cast_slice(&cols))?;
        // A failed compile or rejected draw still leaves this write in flight.
        slot.last = LastUse::from(write);
        Ok(index)
    }

    pub(super) fn render_frame(
        &mut self,
        queue: &mut Queue<B>,
        presenter: &mut Presenter<B>,
        elapsed: f32,
    ) -> AppResult<()> {
        let frame = presenter.acquire()?;
        let slot = self.prepare_next_slot(queue, elapsed)?;
        let result = present(queue, presenter, frame, |color| {
            vec![self.scene(color, slot)]
        });
        match &result {
            Ok(done) | Err(PresentError::Display { done, .. }) => {
                self.slots[slot].last.record(done)?
            }
            Err(_) => {}
        }
        result?;
        self.next_slot = (slot + 1) % self.slots.len();
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn render_offscreen(
        &mut self,
        device: &Device<B>,
        queue: &mut Queue<B>,
        target: &Texture<B>,
        elapsed: f32,
    ) -> AppResult<()> {
        let slot = self.prepare_next_slot(queue, elapsed)?;
        let commands = CommandBuffer::compile(device, [self.scene(target.into(), slot)])?;
        let done = queue.submit(commands)?;
        self.slots[slot].last.record(&done)?;
        self.next_slot = (slot + 1) % self.slots.len();
        Ok(())
    }
}
