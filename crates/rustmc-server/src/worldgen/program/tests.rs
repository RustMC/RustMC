//! Unit tests for compiled formulas. Formulas of the official data are
//! compared with the reference generator in `terrain::tests`.
//!
//! Why: a formula that is reordered for speed must keep its value.

use std::rc::Rc;

use super::*;
use crate::vanilla::density::{Axis, Node, Tiling};
use crate::worldgen::noise::Rows;

fn node(node: Node) -> Density {
    Density(Rc::new(node))
}

/// Falls from 1 at y 0 to -1 at y 64.
fn slope() -> Density {
    node(Node::Axial {
        axis: Axis::Y,
        tiling: Tiling::ClampToEdge,
        from_coordinate: 0,
        coordinate_range: 64,
        from_value: 1.0,
        coordinate_factor: -1.0 / 32.0,
    })
}

#[test]
fn rows_and_single_values_agree() {
    let formula = node(Node::RangeChoice {
        input: slope(),
        min_inclusive: -0.5,
        max_exclusive: 0.5,
        when_in_range: node(Node::Binary(
            BinaryKind::Mul,
            slope(),
            node(Node::Constant(3.0)),
        )),
        when_out_of_range: node(Node::Unary(UnaryKind::Abs, slope())),
    });
    let mut compiler = Compiler::default();
    let id = compiler.add(&formula).expect("compiles");
    let program = compiler.finish().expect("program");
    let mut column = Column::new(&program);
    let rows = Rows {
        start: 0.0,
        step: 4.0,
    };
    column.move_to(3, -7, rows);
    let values = column.rows(id, 0..17)[..17].to_vec();
    for (row, value) in values.into_iter().enumerate() {
        let y = row as i32 * 4;
        let base = 1.0 - y as f32 / 32.0;
        let expected = if (-0.5..0.5).contains(&base) {
            base * 3.0
        } else {
            base.abs()
        };
        assert_eq!(value, expected, "y {y}");
        assert_eq!(column.at(id, y), expected, "y {y}");
    }
}

#[test]
fn equal_formulas_are_compiled_once() {
    let mut compiler = Compiler::default();
    let first = compiler.add(&slope()).expect("compiles");
    assert_eq!(compiler.add(&slope()).expect("compiles"), first);
}
