/// Whether `value` is a single path component that can't point anywhere else, like "../escaped"
/// or "x/../../etc": it can be used as a file name, a directory name or a systemd unit name.
pub fn is_path_component(value: &str) -> bool {
    !value.is_empty()
        && !value.contains("..")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::is_path_component;

    #[test]
    fn names_are_path_components() {
        for value in ["ant-on-the-web", "v1.2", "jwt", "antworker002", "a_b"] {
            assert!(is_path_component(value), "{value}");
        }
    }

    #[test]
    fn anything_that_leaves_its_directory_is_not() {
        for value in ["", "..", "../prod", "x/../../etc", "a/b", "a b", "..hidden"] {
            assert!(!is_path_component(value), "{value}");
        }
    }
}
