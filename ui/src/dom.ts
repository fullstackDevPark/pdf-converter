export const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/** DOM 요소 생성 도우미 (문자열은 항상 textContent로 넣는다) */
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & { class?: string } = {},
  ...children: (Node | string | null | undefined)[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  const { class: className, ...rest } = props;
  if (className) node.className = className;
  Object.assign(node, rest);
  for (const c of children) {
    if (c != null) node.append(c);
  }
  return node;
}
