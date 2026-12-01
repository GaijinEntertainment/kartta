export interface Widget {
  draw(): void;
}

export class Button implements Widget {
  draw(): void {}
}

export function render(widget: Widget): void {
  widget.draw();
}
