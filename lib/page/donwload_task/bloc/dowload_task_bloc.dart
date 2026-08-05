import 'dart:async';

import 'package:bloc/bloc.dart';

import 'package:freezed_annotation/freezed_annotation.dart';
import 'package:zephyr/main.dart';
import 'package:zephyr/object_box/model.dart';
import 'package:zephyr/object_box/objectbox.g.dart';
import 'package:zephyr/service/download/download_queue_manager.dart';
import 'package:zephyr/service/download/download_task_status.dart';
import 'package:zephyr/i18n/strings.g.dart';

part 'dowload_task_bloc.freezed.dart';
part 'dowload_task_event.dart';
part 'dowload_task_state.dart';

class DowloadTaskBloc extends Bloc<DowloadTaskEvent, DowloadTaskState> {
  StreamSubscription? _watchSubscription;

  DowloadTaskBloc() : super(_Initial()) {
    on<DowloadTaskEvent>(_onEvent);
  }

  void _onEvent(DowloadTaskEvent event, Emitter<DowloadTaskState> emit) {
    event.when(
      started: () => _watchTasks(emit),
      tasksUpdated: (tasks) => _handleTasksUpdated(tasks, emit),
      taskDeleted: (taskId) => _deleteTask(taskId, emit),
      cancelCurrentTask: () => _cancelCurrentTask(emit),
      clearCompleted: () => _clearCompletedTasks(emit),
    );
  }

  void _watchTasks(Emitter<DowloadTaskState> emit) {
    final watchedQuery = objectbox.downloadTaskBox
        .query(DownloadTask_.id.greaterThan(0))
        .order(DownloadTask_.id)
        .watch();

    _watchSubscription = watchedQuery.listen((query) {
      final tasks = query.find();
      add(DowloadTaskEvent.tasksUpdated(tasks));
    });

    _refreshTasks(emit);
  }

  void _refreshTasks(Emitter<DowloadTaskState> emit) {
    final tasks = objectbox.downloadTaskBox
        .query(DownloadTask_.id.greaterThan(0))
        .order(DownloadTask_.id)
        .build()
        .find();

    final pendingCount = tasks
        .where(
          (task) => isDownloadTaskPendingState(
            isCompleted: task.isCompleted,
            isDownloading: task.isDownloading,
            status: task.status,
          ),
        )
        .length;
    emit(DowloadTaskState.loaded(tasks: tasks, pendingCount: pendingCount));
  }

  void _handleTasksUpdated(
    List<DownloadTask> tasks,
    Emitter<DowloadTaskState> emit,
  ) {
    _refreshTasks(emit);
  }

  void _deleteTask(int taskId, Emitter<DowloadTaskState> emit) {
    objectbox.downloadTaskBox.remove(taskId);
  }

  void _cancelCurrentTask(Emitter<DowloadTaskState> emit) {
    DownloadQueueManager.instance.cancelCurrentTask();
  }

  void _clearCompletedTasks(Emitter<DowloadTaskState> emit) {
    final completedTasks = objectbox.downloadTaskBox
        .query(DownloadTask_.isCompleted.equals(true))
        .build()
        .find();

    final removable = completedTasks
        .where((task) => task.status == t.download.notificationCompleteTitle)
        .map((task) => task.id)
        .toList();
    if (removable.isNotEmpty) {
      objectbox.downloadTaskBox.removeMany(removable);
    }
  }

  @override
  Future<void> close() {
    _watchSubscription?.cancel();
    return super.close();
  }
}
