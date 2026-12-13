type Word = {
  left: number;
  right: number;
  top: number;
  width: number;
  size: number;
  length: number;
};
type Placement = { left: number; width: number; size: number };

// 按行从左往右排。缩小前一条时保留其左边界，避免挤回更早的注音。
export function placeGlosses(words: Word[], limit: number) {
  const result: (Placement | undefined)[] = Array(words.length);
  const line: number[] = [];
  for (const [i, word] of words.entries()) {
    if (line.length && Math.abs(words[line[0]].top - word.top) > 2)
      line.length = 0;
    if (word.left >= limit || word.right <= 0) continue;
    const center = (word.left + word.right) / 2;
    while (true) {
      const j = line.at(-1);
      const prev = j === undefined ? undefined : result[j];
      const previousWord = j === undefined ? undefined : words[j];
      let placed = false;
      const minimum = Math.min(8, word.size);
      for (
        let size = word.size;
        size >= minimum;
        size = Math.max(minimum, size - 1)
      ) {
        const width = Math.ceil((word.width * size) / word.size);
        const prevSize = prev ? Math.min(prev.size, size) : 0;
        // 从原始测量值缩放，避免重复向上取整挤掉相邻注音。
        const prevWidth = previousWord
          ? Math.ceil((previousWord.width * prevSize) / previousWord.size)
          : 0;
        const start = prev ? prev.left + prevWidth + 1 : 0;
        const left = Math.max(
          start,
          Math.min(center - width / 2, limit - width),
        );
        if (left + width <= limit && left <= word.right) {
          if (prev) {
            prev.size = prevSize;
            prev.width = prevWidth;
          }
          result[i] = { left, width, size };
          line.push(i);
          placed = true;
          break;
        }
        if (size === minimum) break;
      }
      if (
        placed ||
        j === undefined ||
        words[j].length <= word.length ||
        Math.ceil((word.width * minimum) / word.size) > limit
      )
        break;
      result[j] = undefined;
      line.pop();
    }
  }
  return result;
}
