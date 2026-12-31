use super::*;

#[test]
fn ag_blocking_picker_preserves_surrounding_lines() {
    let text = "before\nUse request_user_input_async here\nafter";
    let mut result = text.to_owned();
    apply(&mut result, true, false);
    assert_eq!(result, text);
    apply(&mut result, true, true);
    assert_eq!(result, format!("before\n{PICKER}\nafter"));
}
