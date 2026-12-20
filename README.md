# gpu 0.3.0

单线程 GPU 编程模型。每个设备配一条队列，后端提供原生对象、命令编码、提交和完成通知。核心只依赖标准库和 `thiserror`。默认特性 `wgpu-backend` 提供实际渲染，关闭后仍可使用验证后端和外部实现。

## 一帧如何交接

以 `examples/cube/render.rs` 为例，应用轮换使用两个槽位。每个槽位先等待自己的上次使用完成，再提交 uniform 写入 W，最后提交绘制 F 并尝试呈现。W 和 F 是同一条时间线上的两次独立提交。

| 操作结果 | 槽位下一次要等什么 | Presenter 关闭前要检查什么 |
|---|---|---|
| 等待旧帧失败 | 仍等旧帧 | 原有条件不变 |
| W 已受理，F 编译失败或被拒绝 | W | 仍检查上次受理的帧 |
| F 已受理，呈现失败 | F | F 和显示端的关闭结果 |
| F 呈现成功 | F | F 和显示端的关闭结果 |

`LastUse` 保存一份完成凭据。槽位用 `wait` 阻塞复用，Presenter 用 `poll` 判断能否关闭。两者独立清除自己的凭据。等待失败或轮询未完成时保留凭据。`record` 只合并同一时间线的凭据，迟到的旧凭据不能缩短等待范围。示例只在整帧成功后轮换槽位。窗口循环遇错退出，重试行为由 `examples/cube/retry.rs` 验证。

## 提交边界

- `src/queue/mod.rs` 提供提交和写入入口。`state.rs` 将设备、访问表和时间线固定在同一个 Queue 内。操作模块不能直接替换这些字段。
- `src/queue/access/` 通过 `Table::transition` 校验一批访问。`access::Transition` 独占访问表，向后端提供只读依赖，调用 `apply(self)` 才发布变化。仅保活的资源留在 `Retained` 中，不产生访问记录。
- `src/queue/submit.rs` 将后端受理和两次发布放在一起。受理前已准备好容量和保活资源。拒绝时释放临时借用，提交序号不变。受理后先应用访问变化，再通过一次性函数把栅栏和资源移交在途队列。Rust 可以防止重复消费，受理后必须完成两次发布的顺序由 `dispatch` 保证。
- `src/queue/readback.rs` 先检查设备和纹理用途，再等待已有提交。单次同步读回通过 `Table::with_read` 直接借用已有记录，读取失败保留原访问状态。
- `src/queue/timeline/` 只持久保存完成序号和在途队列。最新提交号等于完成序号加在途数量。`reserve` 检查序号上限并预留容量，期间允许已有凭据推进完成前缀。`observe.rs` 在调用栅栏和释放资源前结束内部借用，返回后依据最新进度结清。`completion.rs` 定义完成凭据和独立的等待关系。
- `src/presentation/cross.rs` 组合借帧、提交、呈现和关闭。帧的借用只由 `Loan` 归还。显示失败通过 `PresentError::Display { done, error }` 返回已受理的凭据。等待 `done` 即可复用相关资源，后续无关工作可以继续在途。

## 构建

解压后进入 gpu 目录。已验证的工具链为 Linux x86_64、Rust 1.88.0。首次构建需要 crates.io 访问或本地依赖缓存。Cargo.lock 随源码提供。完整验证可运行 `sh verify.sh`。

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
let done = present(&mut queue, &mut presenter, frame, |color| {
    vec![Command::Render(RenderPass {
        color,
        depth: None,
        clear: [0.1, 0.2, 0.3, 1.0],
        draws: vec![],
    })]
})?;
assert_eq!(presenter.close(), Err(CloseError::Lease(LeaseError::Busy)));
done.wait()?;
assert_eq!(queue.pending(), 0);
presenter.close()?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

## 协议与实现边界

* R1。Queue、Completion 共享一条完成时间线。成功观察序号 n，表示此前所有工作完成。等待失败保留记录。Queue 销毁后仍可用 Completion 重试。最后一个观察者也销毁且等待仍失败时，Fence::retire 必须接管 Retained，直到访问停止。验证后端同步终止模拟工作。具体后端负责兑现这个保证。
* R2。绑定仅保活，实际非零索引绘制按当时生效的顶点、索引及组内资源登记读取。检查索引数量和缓冲区字节范围，不扫描 GPU 中每个索引的值。每个资源按身份去重，后端接受提交后仅保留资源和必要的显示对象。
* R3。复制后显式声明 TransferWrite 到 VertexRead、IndexRead 或 ShaderRead。无关附件的绘制可以先执行，真正依赖待转换资源的绘制会被拒绝。每次命令编译结束前必须完成本次上传的转换。队列按提交次序解析 Dependency 列表，原生命令接受后才更新资源访问状态。相同操作中的不同资源没有先后要求。附件始终清除。同步 read_rgba 在 drain 后完成。wgpu 依据实际用途自动插入原生屏障。需要显式同步的实现可以将最终编码推迟到 submit。
* R4。移除 Memory 枚举和 BufferDesc.memory。使用 BufferDesc { size, usage }。Staging 用于上传，Uniform、Vertex、Index 的存储由后端决定。写入通过 Queue::write_buffer 提交。首次写入需覆盖缓冲区，之后允许局部写入。偏移、行距和缓冲大小按四字节对齐。wgpu 对非原生对齐的纹理行逐行复制。
* R5。呈现使用自由函数 `present`。仅构建闭包可以取得帧的颜色目标，丢弃未提交的帧会自动归还图像。借帧中或 GPU 尚未完成时，`Presenter::close` 返回 `CloseError::Lease(LeaseError::Busy)`。直接丢弃 Presenter 时，在途提交保留显示对象。GPU 完成无法证明已上屏，`Image::present` 的实现负责保留呈现系统仍需的物料。
* R6。资源使用 Backend 关联类型。泛型客户端示例见 examples/cube/main.rs。Device::pair 接入独立后端，Presenter::new 接入 Display。外部装配示例在 tests/external.rs。提交凭据和资源保活采用类型无关的协议，核心无需 Any 或向下转型。外部后端须保证一条原生队列的前缀完成语义和错误返回时的物料安全。

## 回归测试

| 0.2.0 复现项 | src/tests.rs |
|---|---|
| 仅绑定未初始化资源 | binding_without_draw_is_not_a_read |
| 等待 B 后 A 仍未完成 | waiting_later_retires_prefix |
| 等待失败并销毁队列 | failed_drop_retains_until_retry |
| GPU 未完成时关闭表面 | close_blocks_inflight_frame |

完整测试还覆盖被覆盖的绑定、跨提交依赖、最后观察者销毁、呈现失败、表面提前释放及后端延迟关闭。tests/adapter.rs 和 examples/cube 覆盖真实 API 离屏读回。当前只支持 WGSL、组 0、固定 vertex 与 fragment 入口、二维纹理、u16 索引、三角形及可选 Depth32。未实现设备丢失重建或窗口重建。未在物理 GPU 和桌面窗口上实测。
