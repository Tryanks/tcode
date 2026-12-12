"""Visit the configured-host login with a second, fresh browser context."""
def capture_auth(browser, origin, options, output, status):
    # The main browser just set a random password on this isolated loopback host.
    # This second context has no registration or stored cookie for that server.
    context = browser.new_context(**options)
    try:
        page = context.new_page()
        page.goto(origin, wait_until='domcontentloaded')
        form = page.locator('#auth')
        password = form.locator('input[name=password]')
        password.wait_for(timeout=60000)
        assert form.locator('input[name=confirm]').is_hidden()
        title = form.locator('h1').inner_text()
        assert form.locator('button').inner_text() == title
        page.screenshot(path=output / 'browser-login.png')
        status['browser-login'] = {'captured':True, 'witness':title + ' on a configured host with one visible password field'}
    finally:
        context.close()
