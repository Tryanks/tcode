"""Resize the connected inspector and measure the two rendered panel surfaces."""

from collections import Counter

from PIL import Image

from web_narrow import observe


def verify_boundaries(page, output, results):
    if not results.get('web-narrow-pull-requests', {}).get('captured'):
        raise RuntimeError('The pull request inspector did not open.')
    for width in (640, 647, 648, 649):
        page.set_viewport_size({'width': width, 'height': 844})
        page.wait_for_timeout(1000)
        name = f'web-dock-{width}'
        result = observe(page, output, name, ['No linked pull requests', 'Link pull request'], timeout=10)
        if not result['captured']:
            raise RuntimeError(f'The inspector disappeared at {width} px.')
        with Image.open(output / (name + '.png')) as image:
            frame = image.convert('RGB')
        # A long column outside the header, empty-state controls, and composer
        # gives the surface color even if one line of text crosses the sample.
        def surface(x):
            return Counter(frame.getpixel((x, y)) for y in range(92, 723)).most_common(1)[0][0]
        if frame.size != (width, 844):
            raise RuntimeError(f'Expected {width}×844, captured {frame.size}.')
        right = surface(width - 4)
        left = surface(4)
        edge = next((x for x in range(width - 5, 0, -1) if surface(x) != right), 0)
        result.update(covered=(left == right), right_surface_x=edge + 1, width=width, height=844)
        results[name] = result
        if width < 648 and left != right:
            raise RuntimeError(f'At {width} px the drawer was docked at x={edge}.')
        if width >= 648 and (left == right or not 325 <= edge + 1 <= 332):
            raise RuntimeError(f'At {width} px the right drawer began at x={edge + 1}.')
