use embedded_graphics::{
    mono_font::{MonoFont, MonoTextStyleBuilder},
    pixelcolor::PixelColor,
    prelude::*,
    primitives::{Line, PrimitiveStyle, Rectangle},
    text::{Baseline, Text as EgText},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    Title,
    Status,
    Label,
    Value,
    Line,
    Selected,
    Notice,
    Ticker,
}

pub(crate) trait Painter {
    type Color: PixelColor + Copy;
    type Error;

    fn clear(&mut self, color: Self::Color) -> Result<(), Self::Error>;
    fn text(
        &mut self,
        role: TextRole,
        position: Point,
        visible: &str,
        font: &'static MonoFont<'static>,
        color: Self::Color,
        background: Option<Self::Color>,
    ) -> Result<(), Self::Error>;
    fn fill(&mut self, area: Rectangle, color: Self::Color) -> Result<(), Self::Error>;
    fn line(&mut self, line: Line, color: Self::Color) -> Result<(), Self::Error>;
}

pub(super) struct Pixels<'a, D>(pub(super) &'a mut D);

impl<D> Painter for Pixels<'_, D>
where
    D: DrawTarget,
    D::Color: PixelColor + Copy,
{
    type Color = D::Color;
    type Error = D::Error;

    fn clear(&mut self, color: D::Color) -> Result<(), D::Error> {
        self.0.clear(color)
    }

    fn text(
        &mut self,
        _role: TextRole,
        position: Point,
        visible: &str,
        font: &'static MonoFont<'static>,
        color: D::Color,
        background: Option<D::Color>,
    ) -> Result<(), D::Error> {
        let builder = MonoTextStyleBuilder::new().font(font).text_color(color);
        let style = if let Some(background) = background {
            builder.background_color(background).build()
        } else {
            builder.build()
        };
        EgText::with_baseline(visible, position, style, Baseline::Top).draw(self.0)?;
        Ok(())
    }

    fn fill(&mut self, area: Rectangle, color: D::Color) -> Result<(), D::Error> {
        area.into_styled(PrimitiveStyle::with_fill(color))
            .draw(self.0)
    }

    fn line(&mut self, line: Line, color: D::Color) -> Result<(), D::Error> {
        line.into_styled(PrimitiveStyle::with_stroke(color, 1))
            .draw(self.0)
    }
}
