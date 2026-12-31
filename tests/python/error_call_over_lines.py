class Box:
    def __init__(self, value):
        self.value = value

    def divide(self, first, second):
        return (
            self.value
            + first
            // second
        )


def start(box):
    return (
        box
        .divide(
            1,
            second=0,
        )
    )


print("before")
start(
    Box(
        5,
    ),
)
