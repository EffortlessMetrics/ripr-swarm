class Parser:
    def parse(self, kind):
        led = getattr(self, "_token_led_%s" % kind)
        return led(kind)

    def handles(self, kind):
        return getattr(self, "_check_%s" % kind, None) is not None

    def _token_led_dot(self, kind):
        return kind + "!"

    def _check_dot(self, kind):
        return kind + "?"
