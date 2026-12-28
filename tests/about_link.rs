//! 「關於」視窗的 Slint 標誌不得走到內建的 `Platform.open-url`。
//!
//! 獨立成一個測試執行檔：放進 imb-c 會把整個介面連結進單元測試，執行檔大五倍；
//! 而那些測試以自身執行檔充當引擎，每次啟動都要複製並計算雜湊，會超過各自的時限。
use slint::{
    ComponentHandle, LogicalPosition, SharedString,
    platform::{
        Key, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

slint::slint! {
    #[edition = "1.19"]
    export { AboutWindow } from "../src/ui/auxiliary.slint";
}

/// 內建的 `Platform.open-url` 只記錄，不開瀏覽器。
struct Recorder {
    window: Rc<MinimalSoftwareWindow>,
    opened: Rc<RefCell<Vec<String>>>,
}
impl Platform for Recorder {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.window))
    }
    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        self.opened.borrow_mut().push(url.to_owned());
        Ok(())
    }
}

#[test]
fn about_logo_never_reaches_builtin_open_url() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let opened = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Recorder {
        window: Rc::clone(&window),
        opened: Rc::clone(&opened),
    }))
    .unwrap();
    let about = AboutWindow::new().unwrap();
    let clicks = Rc::new(Cell::new(0));
    let count = Rc::clone(&clicks);
    about.on_open_slint_website(move || count.set(count.get() + 1));
    window.set_size(slint::PhysicalSize::new(680, 600));
    about.show().unwrap();
    let send = |event| about.window().dispatch_event(event);

    // 整個視窗逐格點擊，涵蓋標誌、版本文字與四周留白。
    for y in (4_u16..600).step_by(8) {
        for x in (4_u16..680).step_by(16) {
            let position = LogicalPosition::new(x.into(), y.into());
            let button = PointerEventButton::Left;
            send(WindowEvent::PointerMoved { position });
            send(WindowEvent::PointerPressed { position, button });
            send(WindowEvent::PointerReleased { position, button });
        }
    }
    let builtin = opened.take();
    assert!(
        builtin.is_empty(),
        "滑鼠仍觸發內建連結：{:?}",
        builtin.first()
    );
    let by_pointer = clicks.get();
    assert!(by_pointer > 0, "點擊標誌必須觸發自己的回呼");

    // 逐一移動焦點，每站都按 Enter 與空白鍵。
    for _ in 0..12 {
        for key in [Key::Tab, Key::Return, Key::Space] {
            let text = SharedString::from(key);
            send(WindowEvent::KeyPressed { text: text.clone() });
            send(WindowEvent::KeyReleased { text });
        }
    }
    assert_eq!(clicks.get(), by_pointer, "鍵盤不應觸發連結");
    assert!(opened.borrow().is_empty(), "鍵盤觸發了內建連結");
}
