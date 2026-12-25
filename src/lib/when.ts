export function when(time: number) {
  const date = new Date(time);
  const clock = date.toTimeString().slice(0, 5);
  return date.toDateString() === new Date().toDateString() ? clock : `${date.getMonth() + 1}/${date.getDate()} ${clock}`;
}
