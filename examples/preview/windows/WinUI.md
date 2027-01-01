# WinUI 3 and DX12

[Hosted launch](../../../docs/integration/viewers.md) · [Frame contract](../../../docs/integration/preview.md#windows) · [Native receiver](src/main.rs)

This integration sketch targets a WinUI 3 desktop owner. It has not been run on Windows.

1. Use the receiver's private duplex message pipe and restricted process inheritance.
   Add distinct events and control pipes, plus input for live racing. Keep the
   child process handle for `DuplicateHandle`. Drain all channels off the UI thread.
2. Create the D3D12 device on the producer adapter. Match its LUID and verify
   resource import. Use a direct command queue, a flip-model composition swap
   chain and a WinUI `SwapChainPanel`. Attach it on the UI thread.
3. Validate each packet and open its duplicated NT handle with
   `ID3D12Device::OpenSharedHandle`. Close the duplicate. Cache by process,
   generation and slot. On generation change retire old views after their fences.
4. Draw a textured quad or copy equal-format, equal-size frames. Transition the
   source from COMMON and return it to COMMON. Present and release the slot
   only after the consumer queue fence completes. Return stale frames too.
5. Convert pointer positions relative to the fitted image. Forward focus loss
   and disconnect on close. Keep heartbeats independent of frame arrival.

The example presents an opaque race. For a showroom over a custom background,
check `preview.hosted.showroomAlpha` in the session schema. If it is missing
or `unspecified`, verify the imported texture first. When the texture contains
premultiplied alpha, draw the background and then blend the textured quad
with `D3D12_BLEND_ONE` and `D3D12_BLEND_INV_SRC_ALPHA` for source and destination
color. Keep `DXGI_ALPHA_MODE_IGNORE` for that fully composited output.
Copying the frame directly to this swap chain would hide the background.
See [showroom compositing](../../../docs/integration/preview.md#showroom-compositing).

The C++/WinRT fragment assumes an initialized panel, matching DX12 command
queue and DXGI factory. Include the WinUI 3 native swap-chain interop header.
Use the panel's composition scale to calculate the physical dimensions.

```cpp
DXGI_SWAP_CHAIN_DESC1 desc{};
desc.Width = width;
desc.Height = height;
desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
desc.SampleDesc.Count = 1;
desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
desc.BufferCount = 2;
desc.Scaling = DXGI_SCALING_STRETCH;
desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
desc.AlphaMode = DXGI_ALPHA_MODE_IGNORE;
winrt::com_ptr<IDXGISwapChain1> chain;
winrt::check_hresult(factory->CreateSwapChainForComposition(
    queue.get(), &desc, nullptr, chain.put()));
auto native = panel.as<ISwapChainPanelNative>();
winrt::check_hresult(native->SetSwapChain(chain.get()));
```
