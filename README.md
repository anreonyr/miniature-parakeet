# gpu 0.3.0 · S1 实验副本

本副本沿用 0.3.0 包版本，仅验证资源身份与两个局部状态机。设计、边界及测试见 [S1.md](S1.md)。运行 `sh verify.sh` 可复核构建与原有及新增测试。

单线程、单设备、单队列。核心库只依赖 Rust 标准库与 `thiserror`。默认特性 wgpu-backend 提供实际渲染；关闭后仍可用验证后端和外部实现。示例位于 examples/cube，由应用管理两份 FrameSlot。

## 构建

解压后进入 gpu 目录。已验证的工具链为 Linux x86_64、Rust 1.88.0。首次构建需要 crates.io 访问或本地依赖缓存。Cargo.lock 随源码提供。

```sh
cargo build --locked --lib --examples
cargo run --locked --example cube
```

窗口示例使用固定尺寸。Linux 需 X11 或 XWayland、可用的图形适配器及相应驱动。窗口获取图像失败时退出。没有桌面也可运行离屏测试。

```sh
cargo build --locked --release --no-default-features --lib
cargo tree --locked --no-default-features -e normal
cargo test --locked --no-default-features
cargo test --locked --all-targets -- --include-ignored --test-threads=1
```

最后一条会运行需要适配器的测试。测试后端仅验证语义，不生成像素。开发依赖 glam、winit、bytemuck 用于示例。

## 无图形驱动的最小流程

```rust
use gpu::*;
let (device, mut queue, mut presenter) = Device::validation();
let frame = presenter.acquire()?;
let done = present(&mut queue, &mut presenter, frame, |encoder, color| {
    encoder.begin_render(RenderDesc {
        color,
        depth: None,
        clear: [0.1, 0.2, 0.3, 1.0],
    })?.end();
    Ok(())
})?;
assert_eq!(presenter.close(), Err(CloseError::Lease(LeaseError::Busy)));
done.wait()?;
assert_eq!(queue.pending(), 0);
presenter.close()?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

## 0.2 迁移及实现边界

* R1。Queue、Completion 共享一条完成时间线。成功观察序号 n，表示此前所有工作完成。等待失败保留记录。Queue 销毁后仍可用 Completion 重试。最后一个观察者也销毁且等待仍失败时，Fence::retire 必须接管 Retained，直到访问停止。验证后端同步终止模拟工作。具体后端负责兑现这个保证。
* R2。绑定仅保活，实际非零索引绘制按当时生效的顶点、索引及组内资源登记读取。检查索引数量和缓冲区字节范围，不扫描 GPU 中每个索引的值。每个资源按身份去重，后端接受提交后仅保留资源和必要的显示对象。
* R3。复制后显式声明 TransferWrite 到 VertexRead、IndexRead 或 ShaderRead。无关附件的绘制可以先执行，真正依赖待转换资源的绘制会被拒绝。每次 finish 前必须完成本次上传的转换。队列按提交次序解析 Dependency 列表，原生命令接受后才更新资源访问状态。相同操作中的不同资源没有先后要求。附件始终清除。同步 read_rgba 在 drain 后完成。wgpu 依据实际用途自动插入原生屏障；需要显式同步的实现可以将最终编码推迟到 submit。
* R4。移除 Memory 枚举和 BufferDesc.memory。使用 BufferDesc { size, usage }。Staging 用于上传，Uniform、Vertex、Index 的存储由后端决定。写入通过 Queue::write_buffer 提交。首次写入需覆盖缓冲区，之后允许局部写入。偏移、行距和缓冲大小按四字节对齐。wgpu 对非原生对齐的纹理行逐行复制。
* R5。Frame 移进 CommandEncoder 后由命令拥有，未提交则自动归还。Surface::close 在图像借出或最后一帧 GPU 工作未完成时返回 Busy，可稍后重试。显示后端还可以延迟关闭。提交成功后即使呈现失败，也须 drain。直接丢弃 Surface 时在途记录保留显示对象。GPU 完成无法证明已上屏，Image::present 的实现负责保留呈现系统仍需的物料。
* R6。资源使用 Backend 关联类型。泛型客户端示例见 examples/cube/main.rs。Device::pair 接入独立后端，Surface::new 接入 Display。外部装配示例在 tests/external.rs。提交凭据和资源保活采用类型无关的协议，核心无需 Any 或向下转型。外部后端须保证一条原生队列的前缀完成语义和错误返回时的物料安全。

## 回归测试

| 0.2.0 复现项 | src/tests.rs |
|---|---|
| 仅绑定未初始化资源 | binding_without_draw_is_not_a_read |
| 等待 B 后 A 仍未完成 | waiting_later_retires_prefix |
| 等待失败并销毁队列 | failed_drop_retains_until_retry |
| GPU 未完成时关闭表面 | close_blocks_inflight_frame |

完整测试还覆盖被覆盖的绑定、跨提交依赖、最后观察者销毁、呈现失败、表面提前释放及后端延迟关闭。tests/adapter.rs 和 examples/cube 覆盖真实 API 离屏读回。当前只支持 WGSL、组 0、固定 vertex 与 fragment 入口、二维纹理、u16 索引、三角形及可选 Depth32。未实现设备丢失重建或窗口重建。未在物理 GPU 和桌面窗口上实测。
