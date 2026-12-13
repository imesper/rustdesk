use cocoa::{
    base::id,
    foundation::{NSArray, NSString, NSURL},
};
use hbb_common::log;
use objc::runtime::{Object, Sel, BOOL};

// tao's macOS app delegate declares these two symbols as `extern "C"`
// unconditionally (tao/src/platform_impl/macos/app_delegate.rs), so any build
// that links tao on macOS needs them. The sciter-ui build provides them from
// `platform::delegate`; without that feature they must come from here.
#[no_mangle]
extern "C" fn handle_open_urls(_this: &Object, _cmd: Sel, _: id, urls: id) {
    unsafe {
        use std::ffi::CStr;
        for i in 0..urls.count() {
            let theurl = CStr::from_ptr(urls.objectAtIndex(i).absoluteString().UTF8String())
                .to_string_lossy()
                .into_owned();
            log::debug!("URL received: {}", theurl);
            std::thread::spawn(move || crate::handle_url_scheme(theurl));
        }
    }
}

#[no_mangle]
extern "C" fn service_should_handle_reopen(
    _this: &Object,
    _cmd: Sel,
    _sender: id,
    _has_visible_windows: BOOL,
) -> BOOL {
    log::debug!("Invoking the main rustdesk process");
    std::thread::spawn(move || crate::handle_url_scheme("".to_string()));
    objc::runtime::NO
}
