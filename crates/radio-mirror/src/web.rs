use alloc::{string::String, vec::Vec};

use radio_face::decode_snapshot;
use wasm_bindgen::{Clamped, prelude::*};

use crate::{mirror, names};

fn js<E: core::fmt::Display>(error: E) -> JsError {
    JsError::new(&alloc::format!("{error}"))
}

fn theme_from(
    palette: Option<Vec<u32>>,
    surface: radio_face::Surface,
) -> Result<radio_face::Theme<embedded_graphics::pixelcolor::Rgb888>, JsError> {
    match palette.as_deref() {
        None => Ok(mirror::mono_theme()),
        Some([background, foreground, muted, accent]) => Ok(mirror::theme_from_rgb(
            *background,
            *foreground,
            *muted,
            *accent,
        )),
        Some([]) => Ok(mirror::receipt_theme(surface)),
        Some(_) => Err(JsError::new(
            "palette is [background, foreground, muted, accent] as 0xRRGGBB",
        )),
    }
}

#[cfg(feature = "json")]
fn host_from(json: Option<String>) -> Result<Option<radio_face::HostSnapshot>, JsError> {
    json.map(|json| crate::input::host_from_json(&json).map_err(js))
        .transpose()
}

#[wasm_bindgen]
pub struct RadioMirror {
    inner: mirror::Mirror,
}

#[wasm_bindgen]
impl RadioMirror {
    #[wasm_bindgen(constructor)]
    pub fn new(surface: &str, input: &str) -> Result<RadioMirror, JsError> {
        Ok(Self {
            inner: mirror::Mirror::new(
                names::surface(surface).map_err(js)?,
                names::input_profile(input).map_err(js)?,
            ),
        })
    }

    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.inner.surface().size().width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.inner.surface().size().height
    }

    pub fn set_input(&mut self, input: &str) -> Result<(), JsError> {
        self.inner
            .set_profile(names::input_profile(input).map_err(js)?);
        Ok(())
    }

    pub fn set_palette(&mut self, palette: Option<Vec<u32>>) -> Result<(), JsError> {
        self.inner
            .set_theme(theme_from(palette, self.inner.surface())?);
        Ok(())
    }

    #[cfg(feature = "json")]
    pub fn set_local_json(&mut self, json: &str) -> Result<(), JsError> {
        self.inner
            .set_local(crate::input::local_from_json(json).map_err(js)?);
        Ok(())
    }

    #[cfg(feature = "json")]
    pub fn set_host_json(&mut self, json: Option<String>) -> Result<(), JsError> {
        self.inner.set_host(host_from(json)?);
        Ok(())
    }

    pub fn set_host_wire(&mut self, bytes: &[u8]) -> Result<(), JsError> {
        let host = decode_snapshot(bytes).map_err(|error| js(alloc::format!("{error:?}")))?;
        self.inner.set_host(Some(host));
        Ok(())
    }

    pub fn age_host(&mut self, elapsed_secs: u32) -> bool {
        self.inner.age_host(elapsed_secs)
    }

    pub fn press(&mut self, event: &str) -> Result<String, JsError> {
        let event = names::input_event(event).map_err(js)?;
        Ok(names::action_name(self.inner.press(event)))
    }

    pub fn edge(
        &mut self,
        button: &str,
        pressed: bool,
        now_ms: u32,
    ) -> Result<Option<String>, JsError> {
        let button = names::button(button).map_err(js)?;
        Ok(self
            .inner
            .edge(button, pressed, now_ms)
            .map(|(event, action)| {
                alloc::format!(
                    "{} {}",
                    names::input_event_name(event),
                    names::action_name(action)
                )
            }))
    }

    pub fn screen(&self) -> String {
        names::screen_name(self.inner.screen())
    }

    #[wasm_bindgen(getter)]
    pub fn brightness(&self) -> u8 {
        self.inner.controller().brightness()
    }

    #[wasm_bindgen(getter)]
    pub fn panel_lit(&self) -> bool {
        self.inner.panel_lit()
    }

    pub fn led(&self, signal: &str) -> Result<String, JsError> {
        Ok(names::led_intent_name(self.inner.led(names::led_signal(signal).map_err(js)?)).into())
    }

    pub fn rgba(&mut self) -> Clamped<Vec<u8>> {
        Clamped(self.inner.render().to_vec())
    }

    pub fn rgba_for(&mut self, screen: &str) -> Result<Clamped<Vec<u8>>, JsError> {
        let screen = names::screen(screen).map_err(js)?;
        Ok(Clamped(self.inner.render_screen(screen).to_vec()))
    }

    #[cfg(feature = "canvas")]
    pub fn draw(
        &mut self,
        context: &web_sys::CanvasRenderingContext2d,
        x: f64,
        y: f64,
    ) -> Result<(), JsValue> {
        let size = self.inner.surface().size();
        let image = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
            Clamped(self.inner.render()),
            size.width,
            size.height,
        )?;
        context.put_image_data(&image, x, y)
    }

    pub fn text(&self) -> String {
        self.inner.text().join("\n")
    }

    pub fn text_for(&self, screen: &str) -> Result<String, JsError> {
        let screen = names::screen(screen).map_err(js)?;
        Ok(self.inner.text_for(screen).join("\n"))
    }
}

#[cfg(feature = "json")]
#[wasm_bindgen]
pub fn render_screen(
    surface: &str,
    screen: &str,
    local_json: &str,
    host_json: Option<String>,
    palette: Option<Vec<u32>>,
) -> Result<Clamped<Vec<u8>>, JsError> {
    let surface = names::surface(surface).map_err(js)?;
    let local = crate::input::local_from_json(local_json).map_err(js)?;
    let host = host_from(host_json)?;
    let frame = mirror::render_rgba(
        surface,
        theme_from(palette, surface)?,
        names::screen(screen).map_err(js)?,
        &local,
        host.as_ref(),
    );
    Ok(Clamped(frame.into_rgba()))
}

#[cfg(feature = "json")]
#[wasm_bindgen]
pub fn screen_text(
    surface: &str,
    screen: &str,
    local_json: &str,
    host_json: Option<String>,
) -> Result<String, JsError> {
    let surface = names::surface(surface).map_err(js)?;
    let local = crate::input::local_from_json(local_json).map_err(js)?;
    let host = host_from(host_json)?;
    let screen = names::screen(screen).map_err(js)?;
    Ok(radio_face::render_lines(surface, screen, &local, host.as_ref()).join("\n"))
}
