//! Speed-history canvas graph (download/upload curves with a pulsing
//! live head), drawn fresh each frame from the app's sampling history.

use iced::advanced::graphics::geometry;
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Frame, Path};
use iced::{Color, Element, Point, Rectangle};

use crate::app::Message;
use crate::theme::Colors;

pub struct SpeedGraph {
    pub down: Vec<f64>,
    pub up: Vec<f64>,
    pub colors: Colors,
    pub phase: f32,
}

pub fn speed_graph<'a>(
    down: Vec<f64>,
    up: Vec<f64>,
    colors: Colors,
    phase: f32,
) -> Element<'a, Message> {
    Canvas::new(SpeedGraph {
        down,
        up,
        colors,
        phase,
    })
    .width(iced::Length::Fill)
    .height(118.0)
    .into()
}

impl<Theme, Renderer> canvas::Program<Message, Theme, Renderer> for SpeedGraph
where
    Renderer: geometry::Renderer,
{
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        if w <= 0.0 || h <= 0.0 {
            return vec![frame.into_geometry()];
        }
        let max_v = self
            .down
            .iter()
            .chain(self.up.iter())
            .cloned()
            .fold(1.0f64, f64::max)
            * 1.15;
        // grid lines
        let grid = crate::theme::alpha(self.colors.text, 0.07);
        for i in 1..4 {
            let y = h * (i as f32) / 4.0;
            frame.fill_rectangle(Point::new(0.0, y), iced::Size::new(w, 1.0), grid);
        }
        let plot = |data: &[f64]| -> Vec<Point> {
            let n = data.len().max(2);
            data.iter()
                .enumerate()
                .map(|(i, v)| {
                    let x = (i as f32) / ((n - 1) as f32) * w;
                    let y = h - (((v / max_v) as f32) * (h - 14.0)) - 4.0;
                    Point::new(x, y.clamp(2.0, h - 2.0))
                })
                .collect()
        };
        let draw_series = |frame: &mut Frame<Renderer>,
                           data: &[f64],
                           color: Color,
                           fill_alpha: f32,
                           phase: f32| {
            if data.len() < 2 {
                return;
            }
            let pts = plot(data);
            // filled area under the curve
            let fill_path = Path::new(|p| {
                p.move_to(Point::new(0.0, h));
                p.line_to(pts[0]);
                for i in 1..pts.len() {
                    let prev = pts[i - 1];
                    let cur = pts[i];
                    let mid = Point::new((prev.x + cur.x) / 2.0, (prev.y + cur.y) / 2.0);
                    p.quadratic_curve_to(prev, mid);
                }
                p.line_to(pts[pts.len() - 1]);
                p.line_to(Point::new(w, h));
                p.close();
            });
            frame.fill(&fill_path, crate::theme::alpha(color, fill_alpha));
            // stroke
            let line_path = Path::new(|p| {
                p.move_to(pts[0]);
                for i in 1..pts.len() {
                    let prev = pts[i - 1];
                    let cur = pts[i];
                    let mid = Point::new((prev.x + cur.x) / 2.0, (prev.y + cur.y) / 2.0);
                    p.quadratic_curve_to(prev, mid);
                }
                p.line_to(pts[pts.len() - 1]);
            });
            frame.stroke(
                &line_path,
                canvas::Stroke {
                    style: canvas::Style::Solid(color),
                    width: 2.0,
                    line_cap: canvas::LineCap::Round,
                    line_join: canvas::LineJoin::Round,
                    ..Default::default()
                },
            );
            // pulsing head dot
            if let Some(last) = pts.last().copied() {
                let pulse = 3.0 + (phase.sin() * 0.8).abs();
                let halo = Path::circle(last, pulse + 2.5);
                frame.fill(&halo, crate::theme::alpha(color, 0.25));
                let dot = Path::circle(last, pulse);
                frame.fill(&dot, color);
            }
        };
        draw_series(&mut frame, &self.up, self.colors.accent2, 0.10, self.phase);
        draw_series(&mut frame, &self.down, self.colors.accent, 0.16, self.phase);
        vec![frame.into_geometry()]
    }
}
