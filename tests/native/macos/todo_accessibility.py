"""Read exact ToDo labels for a fresh profile from the fixture asset generation."""


def todo_labels(tree):
    if (tree / "plugin-language.js").is_file():
        return "新建待办事项", "剩余 0 项", "剩余 1 项"
    return "New todo task", "0 remaining", "1 remaining"
